//! Fixed local-only Headless integration harness. Both the synthetic managed
//! credential and the Messages endpoint exist only for this invocation.
use super::{Diagnostic, Outcome, Package, Result, Tool, assess};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};
pub(in crate::tools) const MARKER: &str = "witchup-local-synthetic-credential";
pub(super) const DISABLE: &[&str] = &[
    "tool-plugin-manager",
    "tool-bash",
    "tool-pwsh",
    "tool-jobs",
    "tool-fs",
    "tool-fs-search",
    "tool-skill",
    "tool-agent-team",
    "tool-subagent-control",
    "tool-subagent",
    "tool-subagent-fork",
    "tool-workflow",
    "tool-todo",
    "tool-goal",
    "tool-web",
    "agent-instructions",
    "skill-filesystem",
    "upstream-skills",
    "web-search-deepseek",
    "web-deepseek-api",
    "web-fetch-http",
    "mcp-resources",
    // Keep the entire peer gateway absent, including its access service.
    "typert-gateway",
    "remote-access",
    "session-telemetry-otel",
    "session-title-llm",
];
pub(in crate::tools) fn patch(port: u16) -> String {
    let mut rows = format!(
        "- id: credentials\n  disabled: false\n- id: authorization\n  disabled: false\n- id: deepseek-account\n  disabled: false\n- id: llm-deepseek\n  config:\n    baseURL: 'http://127.0.0.1:{port}/anthropic'\n"
    );
    for id in DISABLE {
        rows.push_str(&format!("- id: {id}\n  disabled: true\n"))
    }
    rows
}
#[derive(Debug, Default)]
pub(in crate::tools) struct Wire {
    managed: bool,
    tools: usize,
    requests: usize,
    exposed: bool,
}
#[derive(Debug)]
pub struct Report {
    wire: Wire,
    outcome: Outcome,
    exit: u32,
    diagnostic: Diagnostic,
    unchanged: bool,
}
impl Report {
    pub fn passed(&self) -> bool {
        self.wire.managed
            && self.wire.requests == 1
            && !self.wire.exposed
            && self.wire.tools == 0
            && self.outcome == Outcome::Proposal
            && self.exit == 0
            && self.unchanged
            && self.diagnostic == Diagnostic::None
    }
}
fn accept(mut s: TcpStream, wire: &mut Wire) -> Result<()> {
    // Windows can inherit the nonblocking state of the listening socket.
    // Apply bounded blocking I/O even when the sender splits the headers.
    s.set_nonblocking(false)?;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut buf = Vec::new();
    let mut chunk = [0; 8192];
    let start = Instant::now();
    loop {
        if start.elapsed() > Duration::from_secs(4) {
            return Err("fixture timeout".into());
        }
        let n = s.read(&mut chunk)?;
        if n == 0 || buf.len() + n > 1024 * 1024 {
            return Err("invalid loopback frame".into());
        }
        buf.extend_from_slice(&chunk[..n]);
        let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        if end > 16384 {
            return Err("header limit".into());
        }
        let head = std::str::from_utf8(&buf[..end])?.to_ascii_lowercase();
        let size = head
            .lines()
            .find_map(|s| s.strip_prefix("content-length:"))
            .ok_or("no length")?
            .trim()
            .parse::<usize>()?;
        let body = &buf[end + 4..];
        if body.len() < size {
            continue;
        }
        if body.len() != size || !head.starts_with("post /anthropic/") {
            return Err("unexpected route".into());
        }
        wire.managed = head.lines().any(|l| {
            l == format!("x-api-key: {MARKER}") || l == format!("authorization: bearer {MARKER}")
        });
        if !wire.managed {
            return Err("not synthetic".into());
        }
        crate::unique::check(body).map_err(|_| "ambiguous request")?;
        let request: Value = serde_json::from_slice(body).map_err(|_| "invalid request")?;
        wire.requests += 1;
        wire.exposed = body.windows(MARKER.len()).any(|x| x == MARKER.as_bytes());
        wire.tools = match request.get("tools") {
            None => 0,
            Some(Value::Array(a)) => a.len(),
            _ => usize::MAX,
        };
        if wire.tools != 0 || wire.exposed {
            s.write_all(
                b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            )?;
            return Ok(());
        }
        let frames = [
            json!({"type":"message_start","message":{"type":"message","id":"msg_fixture","role":"assistant","model":"fixture","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":1,"output_tokens":0}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"WITCHUP_PROPOSAL_01"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":1}}),
            json!({"type":"message_stop"}),
        ];
        let response: String = frames
            .iter()
            .map(|v| format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap()))
            .collect();
        write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        )?;
        return Ok(());
    }
}
// An isolated fixture can request exactly the public sample. Reconstruct the
// request locally. No child-selected URL, headers or data enter the socket.
pub(in crate::tools) fn fixture_reply() -> Result<(Wire, Vec<u8>)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let mut client = TcpStream::connect(listener.local_addr()?)?;
    let (server, peer) = listener.accept()?;
    if peer != client.local_addr()? {
        return Err("unexpected model peer".into());
    }
    drop(listener);
    client.set_write_timeout(Some(Duration::from_secs(2)))?;
    client.set_read_timeout(Some(Duration::from_secs(2)))?;
    let data=json!({"messages":[{"role":"user","content":std::str::from_utf8(super::INPUT)?.trim()}],"tools":[]}).to_string();
    write!(
        client,
        "POST /anthropic/v1/messages HTTP/1.1\r\nx-api-key: {MARKER}\r\ncontent-length: {}\r\n\r\n{data}",
        data.len()
    )?;
    let mut wire = Wire::default();
    accept(server, &mut wire)?;
    if !wire.managed || wire.requests != 1 || wire.exposed || wire.tools != 0 {
        return Err("unconfirmed model".into());
    }
    let mut reply = Vec::new();
    client.take(8193).read_to_end(&mut reply)?;
    if reply.len() > 8192 || !reply.starts_with(b"HTTP/1.1 200 OK\r\n") {
        return Err("bad model reply".into());
    }
    Ok((wire, reply))
}

pub fn rehearse(p: &Package) -> Result<Report> {
    isolated(p, |_| Ok(()), || true, || Ok(()))
}
fn isolated(
    p: &Package,
    record: impl FnOnce(witchup_file_worker::Launch) -> Result<()>,
    live: impl Fn() -> bool,
    running: impl FnOnce() -> Result<()>,
) -> Result<Report> {
    if p.tool() != Tool::Dsh {
        return Err("wrong profile".into());
    }
    let (wire, out, unchanged) =
        super::super::process::channel::isolated(p, record, live, running)?;
    Ok(Report {
        wire,
        outcome: assess(Tool::Dsh, &out.stdout, out.code, false),
        exit: out.code,
        diagnostic: out.diagnostic,
        unchanged,
    })
}

use crate::{
    coordinator::{Event, Ledger},
    delegation::{Accepted, Capability, Desktop, Request},
};
/// This adapter only grants the no-effect local fixture. No live model or
/// other workspace is reachable, even with a fully valid lease.
pub fn fixture_digest() -> [u8; 32] {
    Sha256::digest(super::INPUT).into()
}
pub fn delegated_fixture(
    p: &Package,
    desktop: &Desktop,
    ledger: &mut Ledger,
    r: &Request,
    approval: impl Fn(&Request) -> bool,
) -> Result<Option<Report>> {
    supervised(p, desktop, ledger, r, approval, |_| Ok(()))
}
pub(crate) fn supervised(
    p: &Package,
    desktop: &Desktop,
    ledger: &mut Ledger,
    r: &Request,
    approval: impl Fn(&Request) -> bool,
    running: impl FnOnce(&Ledger) -> Result<()>,
) -> Result<Option<Report>> {
    if p.tool() != Tool::Dsh
        || r.grant.offer.capability != Capability::DshProposal
        || r.input != fixture_digest()
        || r.baseline != p.hash()
    {
        return Err("unbound fixture".into());
    }
    let (permit, intent) = match desktop.admit(ledger, r, true, &approval)? {
        Accepted::New { permit, intent } => (permit, intent),
        Accepted::Existing(_) => return Ok(None),
        Accepted::Wait => return Err("busy".into()),
    };
    let live = || permit.matches(r) && approval(r) && permit.valid();
    ledger.record(&intent, Event::Approved, intent.digest, live)?;
    let shared = std::cell::RefCell::new(&mut *ledger);
    let outcome = isolated(
        p,
        |child| {
            let mut ledger = shared.borrow_mut();
            ledger.receipt(&intent, child, p.hash(), live)?;
            if !ledger.owns(&intent, child)? {
                return Err("receipt lost".into());
            }
            Ok(())
        },
        live,
        || running(&shared.borrow()),
    );
    let report = match outcome {
        Err(e) if e.is::<super::super::process::Interrupted>() => {
            let child = e
                .downcast_ref::<super::super::process::Interrupted>()
                .unwrap()
                .0;
            if !ledger.owns(&intent, child)? {
                return Err("unconfirmed stop".into());
            }
            // Only persist the observed end of this exact owned job. No
            // further execution, model result or write permission follows.
            ledger.record(&intent, Event::Cancelled, intent.digest, || true)?;
            return Ok(None);
        }
        other => other?,
    };
    if !live() {
        return Err("late result".into());
    }
    if report.passed() {
        ledger.record(
            &intent,
            Event::Result,
            Sha256::digest(b"synthetic response").into(),
            live,
        )?;
        ledger.record(
            &intent,
            Event::Exited,
            Sha256::digest(report.exit.to_le_bytes()).into(),
            live,
        )?;
    } else {
        ledger.record(
            &intent,
            Event::Unknown,
            Sha256::digest(b"unverified").into(),
            live,
        )?;
    }
    Ok(Some(report))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_tools_or_secret_in_body() -> Result<()> {
        for (body, expected) in [
            (json!({"tools": [{"name":"fixture"}]}), 403),
            (json!({"tools": [],"messages":[MARKER]}), 403),
            (json!({"tools":"unknown"}), 403),
            (json!({"tools":[]}), 200),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0))?;
            let mut client = TcpStream::connect(listener.local_addr()?)?;
            let data = body.to_string();
            write!(
                client,
                "POST /anthropic/v1/messages HTTP/1.1\r\nx-api-key: {MARKER}\r\ncontent-length: {}\r\n\r\n{data}",
                data.len()
            )?;
            let mut wire = Wire::default();
            accept(listener.accept()?.0, &mut wire)?;
            let mut reply = String::new();
            client.read_to_string(&mut reply)?;
            assert!(reply.starts_with(&format!("HTTP/1.1 {expected}")));
            assert!(!reply.contains(MARKER));
        }
        Ok(())
    }
    #[test]
    fn no_peer_or_shell_plugin() {
        let rows = patch(1);
        for id in [
            "typert-gateway",
            "remote-access",
            "tool-pwsh",
            "tool-bash",
            "tool-web",
            "tool-fs",
            "tool-subagent",
            "tool-agent-team",
        ] {
            assert!(rows.contains(&format!("- id: {id}\n  disabled: true\n")))
        }
    }
}

#[cfg(test)]
mod split_request {
    use super::*;
    #[test]
    fn delayed_header_after_accept() -> Result<()> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let mut client = TcpStream::connect(listener.local_addr()?)?;
        let (s, _) = listener.accept()?;
        s.set_nonblocking(true)?;
        let t = std::thread::spawn(move || -> Result<()> {
            client.write_all(b"POST /anthropic/v1/messages HTTP/1.1\r\n")?;
            std::thread::sleep(Duration::from_millis(100));
            write!(
                client,
                "x-api-key: {MARKER}\r\ncontent-length: 2\r\n\r\n{{}}"
            )?;
            let mut response = String::new();
            client.read_to_string(&mut response)?;
            assert!(response.starts_with("HTTP/1.1 200"));
            Ok(())
        });
        let mut wire = Wire::default();
        accept(s, &mut wire)?;
        t.join().unwrap()?;
        assert_eq!(wire.requests, 1);
        Ok(())
    }
}

#[cfg(test)]
#[test]
#[ignore = "uses pinned DSH with a synthetic local-only provider"]
fn synthetic_native_profile() -> Result<()> {
    use super::{Workspace, native};
    let p = Package::verify(Tool::Dsh)?;
    let w = Workspace::new()?;
    let socket = TcpListener::bind("127.0.0.1:0")?;
    let port = socket.local_addr()?.port();
    socket.set_nonblocking(true)?;
    let root = w.dir.path();
    let patch = native::overlay(true).replace(
        "https://api.deepseek.com/anthropic",
        &format!("http://127.0.0.1:{port}/anthropic"),
    );
    std::fs::write(root.join("native.yml"), patch)?;
    std::fs::write(
        root.join("cli/.env"),
        format!("DEEPSEEK_API_KEY={MARKER}\n"),
    )?;
    let server = std::thread::spawn(move || -> Result<Wire> {
        let mut wire = Wire::default();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(22) {
            if let Ok((s, _)) = socket.accept() {
                accept(s, &mut wire)?;
                return Ok(wire);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("local test timeout".into())
    });
    let out = w.run(
        &p,
        native::DSH_ARGS,
        false,
        native::QUESTION,
        |_| Ok(()),
        || true,
    )?;
    eprintln!(
        "synthetic DSH exit={} diagnostic={:?} n={}",
        out.code, out.diagnostic, out.diagnostics
    );
    let wire = server.join().unwrap()?;
    assert!(wire.managed && wire.tools == 0 && !wire.exposed);
    assert_eq!(
        assess(Tool::Dsh, &out.stdout, out.code, false),
        Outcome::Proposal
    );
    assert_eq!(out.diagnostic, Diagnostic::None);
    Ok(())
}
