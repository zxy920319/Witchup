//! Fixed local Ollama endpoint. No redirects, proxies, prompts or pull requests.
use crate::Result;
pub(crate) static INFERENCE: std::sync::RwLock<()> = std::sync::RwLock::new(());
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct Resident {
    pub name: String,
    pub digest: String,
    pub size: u64,
    #[serde(default)]
    pub size_vram: u64,
}
#[derive(Deserialize)]
struct Report {
    models: Vec<Resident>,
}
#[derive(Serialize)]
pub struct Loaded {
    pub models: Vec<Resident>,
    #[serde(skip)]
    at: Instant,
}
const LIMIT: usize = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(3);

fn exchange(addr: SocketAddr, model: Option<&str>) -> Result<Vec<u8>> {
    let (route, body) = match model {
        None => ("GET /api/ps", String::new()),
        Some(name) => (
            "POST /api/generate",
            serde_json::json!({"model":name,"keep_alive":0,"stream":false}).to_string(),
        ),
    };
    request(addr, route, &body, WAIT)
}
pub(crate) fn request(
    addr: SocketAddr,
    route: &'static str,
    body: &str,
    wait: Duration,
) -> Result<Vec<u8>> {
    if !addr.ip().is_loopback() || body.len() > 65536 {
        return Err("invalid scope".into());
    }
    let start = Instant::now();
    let mut sock = TcpStream::connect_timeout(&addr, WAIT)?;
    sock.set_write_timeout(Some(WAIT))?;
    write!(
        sock,
        "{route} HTTP/1.0\r\nHost: {addr}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    let mut data = Vec::new();
    let mut buf = [0; 8192];
    loop {
        sock.set_read_timeout(Some(wait.checked_sub(start.elapsed()).ok_or("timeout")?))?;
        let n = sock.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if data.len() + n > LIMIT {
            return Err("response too large".into());
        }
        data.extend_from_slice(&buf[..n]);
    }
    let pos = data
        .windows(4)
        .position(|v| v == b"\r\n\r\n")
        .ok_or("no response")?;
    let mut lines = std::str::from_utf8(&data[..pos])?.lines();
    let status = lines.next().ok_or("no status")?;
    if !status.starts_with("HTTP/1.") || status.split_whitespace().nth(1) != Some("200") {
        return Err("unavailable".into());
    }
    let body = &data[pos + 4..];
    for line in lines {
        let (key, value) = line.split_once(':').ok_or("invalid header")?;
        if key.eq_ignore_ascii_case("transfer-encoding")
            || (key.eq_ignore_ascii_case("content-length")
                && value.trim().parse::<usize>()? != body.len())
        {
            return Err("unexpected framing".into());
        }
    }
    Ok(body.to_vec())
}

fn list(addr: SocketAddr) -> Result<Loaded> {
    let Report { models } = serde_json::from_slice(&exchange(addr, None)?)?;
    let mut seen = std::collections::BTreeSet::new();
    if models.len() > 256
        || models.iter().any(|m| {
            let digest = m.digest.strip_prefix("sha256:").unwrap_or(&m.digest);
            m.name.is_empty()
                || m.name.len() > 256
                || !m
                    .name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"/:._-".contains(&c))
                || m.name.contains("..")
                || !seen.insert(&m.name)
                || digest.len() != 64
                || !digest.bytes().all(|x| x.is_ascii_hexdigit())
        })
    {
        return Err("invalid or ambiguous models".into());
    }
    Ok(Loaded {
        models,
        at: Instant::now(),
    })
}
fn endpoint() -> SocketAddr {
    ([127, 0, 0, 1], 11434).into()
}
pub fn loaded() -> Result<Loaded> {
    list(endpoint())
}
impl Loaded {
    pub fn unload(
        &self,
        dir: &Path,
        index: usize,
        active: impl Fn() -> bool,
        confirm: impl FnOnce(&Resident) -> bool,
    ) -> Result<&'static str> {
        self.release(endpoint(), dir, index, active, confirm)
    }
    fn release(
        &self,
        addr: SocketAddr,
        dir: &Path,
        index: usize,
        active: impl Fn() -> bool,
        confirm: impl FnOnce(&Resident) -> bool,
    ) -> Result<&'static str> {
        let row = self.models.get(index).ok_or("no model")?;
        if INFERENCE.try_write().is_err() {
            return Ok("busy");
        }
        let allowed = || active() && self.at.elapsed().as_secs() < 60;
        if !allowed() || !confirm(row) || !allowed() {
            return Ok("cancelled");
        }
        let Ok(_exclusive) = INFERENCE.try_write() else {
            return Ok("busy");
        };
        let conn = rusqlite::Connection::open(dir.join("witchup.db"))?;
        conn.execute_batch("CREATE TABLE IF NOT EXISTS unload_log(at INTEGER NOT NULL,identity BLOB NOT NULL,status TEXT NOT NULL)")?;
        let identity = Sha256::digest(format!("{}\0{}", row.name, row.digest));
        if !list(addr)?
            .models
            .iter()
            .any(|x| x.name == row.name && x.digest == row.digest)
        {
            return Ok("changed");
        }
        conn.execute(
            "INSERT INTO unload_log VALUES(unixepoch(),?,'unconfirmed')",
            [identity.as_slice()],
        )?;
        let id = conn.last_insert_rowid();
        let result = (|| -> Result<_> {
            if !allowed() {
                return Ok("cancelled");
            }
            let reply: serde_json::Value =
                serde_json::from_slice(&exchange(addr, Some(&row.name))?)?;
            if reply["done"] != true || reply.get("error").is_some() {
                return Ok("unconfirmed");
            }
            for n in 0..5 {
                if n > 0 {
                    std::thread::sleep(Duration::from_millis(400))
                }
                if !active() {
                    break;
                }
                if !list(addr)?.models.iter().any(|m| m.name == row.name) {
                    return Ok("released");
                }
            }
            Ok("unconfirmed")
        })()
        .unwrap_or("unconfirmed");
        conn.execute(
            "UPDATE unload_log SET status=? WHERE rowid=?",
            rusqlite::params![result, id],
        )?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::net::TcpListener;
    #[test]
    fn fixed_scope_release() {
        let a = json!({"name":"sample:1","digest":"a".repeat(64),"size":32,"size_vram":16});
        let b = json!({"name":"keep","digest":"b".repeat(64),"size":8});
        let both = json!({"models":[a,b]});
        let keep = json!({"models":[b]});
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for (i, payload) in [
                both.clone(),
                keep.clone(),
                both,
                json!({"done":true}),
                keep,
                json!({"models":[a,a]}),
            ]
            .into_iter()
            .enumerate()
            {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(WAIT)).unwrap();
                let mut data = Vec::new();
                let mut buf = [0; 1];
                while !data.ends_with(b"\r\n\r\n") {
                    socket.read_exact(&mut buf).unwrap();
                    data.push(buf[0])
                }
                let headers = String::from_utf8(data).unwrap();
                if i == 3 {
                    assert!(headers.starts_with("POST /api/generate HTTP/1.0"));
                    let size = headers
                        .lines()
                        .find_map(|s| s.strip_prefix("Content-Length: "))
                        .unwrap()
                        .parse::<usize>()
                        .unwrap();
                    let mut body = vec![0; size];
                    socket.read_exact(&mut body).unwrap();
                    assert_eq!(
                        serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                        json!({"model":"sample:1","stream":false,"keep_alive":0})
                    );
                } else {
                    assert!(headers.starts_with("GET /api/ps HTTP/1.0"))
                }
                write!(socket, "HTTP/1.0 200 OK\r\n\r\n{payload}").unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let view = list(addr).unwrap();
        assert_eq!(view.models.len(), 2);
        let run = |allow| {
            view.release(addr, dir.path(), 0, || true, |_| allow)
                .unwrap()
        };
        assert_eq!(run(false), "cancelled");
        let mut inference = Some(INFERENCE.read().unwrap());
        assert_eq!(run(true), "busy");
        drop(inference.take());
        assert_eq!(
            view.release(
                addr,
                dir.path(),
                0,
                || true,
                |_| {
                    inference = Some(INFERENCE.read().unwrap());
                    true
                }
            )
            .unwrap(),
            "busy"
        );
        drop(inference);
        assert_eq!(run(true), "changed");
        assert_eq!(run(true), "released");
        assert!(list(addr).is_err());
        server.join().unwrap();
        let db = rusqlite::Connection::open(dir.path().join("witchup.db")).unwrap();
        assert_eq!(
            db.query_row("SELECT group_concat(status) FROM unload_log", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "released"
        );
    }
}
