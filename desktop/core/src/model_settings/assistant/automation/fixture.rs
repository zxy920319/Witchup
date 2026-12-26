//! Test-only trust anchor for an isolated loopback Hub. Never changes the system store.
use super::*;
use std::io::{Read, Write};
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering},
};
static ORIGIN: OnceLock<String> = OnceLock::new();
static CALLS: AtomicUsize = AtomicUsize::new(0);
pub(crate) fn enabled(origin: &str) -> bool {
    ORIGIN.get().is_some_and(|s| s == origin)
}
pub(super) fn inference() {
    CALLS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn send(url: &url::Url, data: &Value, token: &str) -> Result<Value> {
    let origin = url.origin().ascii_serialization();
    if !enabled(&origin) || url.host_str() != Some("127.0.0.1") || url.scheme() != "https" {
        return Err("fixture origin".into());
    }
    let port = url.port().ok_or("port")?;
    let cert =
        native_tls::Certificate::from_der(&std::fs::read(std::env::var("WUMODE_FIXTURE_DER")?)?)?;
    let tls = native_tls::TlsConnector::builder()
        .add_root_certificate(cert)
        .build()?;
    let tcp = std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))?;
    tcp.set_read_timeout(Some(Duration::from_secs(8)))?;
    let mut conn = tls.connect("127.0.0.1", tcp)?;
    let body = serde_json::to_string(data)?;
    write!(
        conn,
        "POST {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: {}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
        url.path(),
        port,
        origin,
        token,
        body.len(),
        body
    )?;
    let mut response = String::new();
    conn.take(2 << 20).read_to_string(&mut response)?;
    let (headers, body) = response.split_once("\r\n\r\n").ok_or("connection lost")?;
    if headers.starts_with("HTTP/1.1 403") {
        return Err(std::io::Error::other(crate::model_http::AssistantDenied).into());
    }
    if !headers.starts_with("HTTP/1.1 200") {
        return Err("request rejected".into());
    }
    Ok(serde_json::from_str(body)?)
}

#[test]
#[ignore = "requires isolated Hub, disposable profile and a real local Ollama model"]
fn live_prompt() -> Result<()> {
    use super::super::{Receiver, entropy};
    use crate::model_settings::{Credential, Preference, Use, update};
    let link: Link = serde_json::from_reader(std::io::stdin().lock())?;
    let model = std::env::var("WUMODE_FIXTURE_MODEL")?;
    assert!(link.origin.starts_with("https://127.0.0.1:"));
    ORIGIN.set(link.origin.clone()).unwrap();
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    update(
        dir,
        Use::Default,
        0,
        Some(Preference {
            protocol: Protocol::Ollama,
            endpoint: "http://127.0.0.1:11434".into(),
            model,
            credential: Credential::Anonymous,
            timeout_seconds: 90,
        }),
    )?;
    let sealed = local_data(entropy(), &serde_json::to_vec(&link)?, true)?;
    db(dir)?.execute("INSERT INTO assistant_link VALUES(1,?)", [sealed])?;
    let mut receiver = Receiver::default();
    let start = std::time::Instant::now();
    let mut pending = false;
    loop {
        receiver.tick(dir, || true)?;
        let c = db(dir)?;
        if c.table_exists(None, "automation_pending")? {
            let n: i64 = c.query_row("SELECT count(*) FROM automation_pending", [], |row| {
                row.get(0)
            })?;
            if n > 0 {
                pending = true
            }
            if n == 0 && pending && receiver.job.as_ref().is_some_and(|j| j.is_finished()) {
                break;
            }
        }
        if start.elapsed() > Duration::from_secs(235) {
            return Err("fixture timeout".into());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    Ok(())
}

#[test]
#[ignore="explicit disposable loopback Hub project summary and synthetic pairing only"]
fn linked_browser() -> Result<()> {
    use super::super::{entropy,projects};
    let (link,project,expected):(Link,String,String)=serde_json::from_reader(std::io::stdin().lock())?;
    assert!(link.origin.starts_with("https://127.0.0.1:"));
    assert!(link.development.is_none());
    ORIGIN.set(link.origin.clone()).unwrap();
    let tmp=tempfile::tempdir()?;
    let dir=tmp.path();
    let sealed=local_data(entropy(),&serde_json::to_vec(&link)?,true)?;
    db(dir)?.execute("INSERT INTO assistant_link VALUES(1,?)",[sealed])?;
    let query=serde_json::from_value(json!({"project":project,"device":link.device,"task":"NEXT-1","check":{"operation":"manual","tool":"other"}}))?;
    let out=projects::read(dir,query,None,None)?;
    assert_eq!(out["state"],expected,"{out}");
    if expected=="ready"{
        assert_eq!(out["match"],"no_repository");
        assert_eq!(out["summary"]["name"],"Next");
        assert_eq!(out["task"]["state"],"checked");
        assert!(out["task"]["url"].as_str().unwrap().ends_with("&ticket=NEXT-1"));
        assert_eq!(out["readiness"]["state"],"ready");
        assert!(out["readiness"]["handoff"].as_array().is_some_and(|a|a.len()==4));
    }else{
        assert!(out["summary"].is_null()&&out["readiness"].is_null()&&out["task"].is_null());
    }
    assert!(super::super::load(dir)?.unwrap().development.is_none());
    assert_eq!(CALLS.load(Ordering::Relaxed),0);
    Ok(())
}
