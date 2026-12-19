//! Single-use test transport. The child can request only the fixed synthetic
//! proposal. It never gets a network socket or access to a real account.
use super::*;
use crate::tools::harness::{
    DSH, INPUT,
    dsh::{MARKER, fixture_reply},
};
use crate::tools::{
    Tool,
    harness::dsh::Wire,
    package::{Package, Pins},
};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
use witchup_file_worker::RuntimeProbe;

const LIMIT: usize = 256 * 1024;
struct Channel {
    pipe: File,
    data: Vec<u8>,
    reply: Option<Wire>,
    port: u16,
}
impl Channel {
    fn pump(&mut self, pid: u32, live: impl Fn() -> bool) -> Result<()> {
        if self.reply.is_some() || pid == 0 {
            return Ok(());
        }
        let mut b = [0; 8192];
        let n = match self.pipe.read(&mut b) {
            Err(e) if matches!(e.raw_os_error(), Some(232 | 233 | 536)) => return Ok(()),
            Err(e) => return Err(e.into()),
            Ok(n) => n,
        };
        if n == 0 {
            return Ok(());
        }
        let mut peer = 0;
        unsafe {
            ok(GetNamedPipeClientProcessId(
                self.pipe.as_raw_handle(),
                &mut peer,
            ))?
        }
        if peer != pid || self.data.len() + n > LIMIT {
            return Err("unexpected model frame".into());
        }
        self.data.extend_from_slice(&b[..n]);
        if !allowed(&self.data, self.port)? {
            return Ok(());
        }
        if !live() {
            return Err("withdrawn before request".into());
        }
        let (wire, reply) = fixture_reply()?;
        if !live() {
            return Err("late model reply".into());
        }
        self.pipe.write_all(&reply)?;
        self.reply = Some(wire);
        Ok(())
    }
}
fn allowed(data: &[u8], port: u16) -> Result<bool> {
    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
        if data.len() > 16384 {
            return Err("header limit".into());
        }
        return Ok(false);
    };
    if end > 16384 {
        return Err("header limit".into());
    }
    let mut lines = std::str::from_utf8(&data[..end])?.split("\r\n");
    if lines.next() != Some("POST /anthropic/v1/messages HTTP/1.1") {
        return Err("wrong method or route".into());
    }
    let mut headers = BTreeMap::new();
    for line in lines {
        let (key, value) = line.split_once(':').ok_or("invalid header")?;
        if key.is_empty()
            || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            || headers
                .insert(key.to_ascii_lowercase(), value.trim())
                .is_some()
        {
            return Err("ambiguous headers".into());
        }
    }
    let length = headers.get("content-length").ok_or("no length")?;
    if !length.bytes().all(|v| v.is_ascii_digit()) {
        return Err("invalid length".into());
    }
    let len = length.parse::<usize>()?;
    let key = headers.get("x-api-key") == Some(&MARKER) && !headers.contains_key("authorization");
    let bearer = headers.get("authorization") == Some(&format!("Bearer {MARKER}").as_str())
        && !headers.contains_key("x-api-key");
    if len == 0
        || len > LIMIT - end - 4
        || headers.contains_key("transfer-encoding")
        || headers.contains_key("content-encoding")
        || headers.contains_key("x-dsh-auth-token")
        || headers.contains_key("proxy-authorization")
        || headers.contains_key("cookie")
        || headers.get("host") != Some(&format!("127.0.0.1:{port}").as_str())
        || !(key || bearer)
    {
        return Err("unbound model request".into());
    }
    let body = &data[end + 4..];
    if body.len() < len {
        return Ok(false);
    }
    if body.len() != len || body.windows(MARKER.len()).any(|x| x == MARKER.as_bytes()) {
        return Err("invalid boundary".into());
    }
    crate::unique::check(body).map_err(|_| "ambiguous model body")?;
    let frame: serde_json::Value = serde_json::from_slice(body)?;
    let messages = frame["messages"].as_array().ok_or("missing messages")?;
    if messages.len() != 1 || messages[0]["role"] != "user" {
        return Err("unexpected conversation".into());
    }
    // The pinned release appends a runtime context block. Discard both
    // blocks locally. The host constructs the entire outbound sample.
    let blocks = messages[0]["content"].as_array().ok_or("missing blocks")?;
    if blocks.len() != 2
        || blocks
            .iter()
            .any(|b| b["type"] != "text" || !b["text"].is_string())
        || blocks[0]["text"].as_str().map(str::trim) != Some(std::str::from_utf8(INPUT)?.trim())
    {
        return Err("unexpected model input".into());
    }
    if frame
        .get("tools")
        .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
        || frame["stream"] != true
        || frame
            .get("tool_choice")
            .is_some_and(|v| v["type"] != "none")
    {
        return Err("unexpected model payload".into());
    }
    Ok(true)
}
pub(in crate::tools) fn isolated(
    source: &Package,
    record: impl FnOnce(Launch) -> Result<()>,
    live: impl Fn() -> bool,
    running: impl FnOnce() -> Result<()>,
) -> Result<(Wire, Output, bool)> {
    let sandbox = RuntimeProbe::new(true)?;
    let root = sandbox.root();
    let staged = source.stage(root, &live)?;
    fs::create_dir(root.join("work"))?;
    fs::create_dir(root.join("scratch/spill"))?;
    exercise(&sandbox, &staged, record, live, running)
}

// Session persistence would walk up to the volume root. With no saved
// sessions, its checkpoint service and Agent teams have no backing store.
// The native coordinator retains the launch and result ledger separately.
pub(super) fn ephemeral(root: &Path, port: u16) -> Result<String> {
    Ok(format!(
        "{}- id: session-persistence-jsonl\n  disabled: true\n- id: session-checkpoint-policy\n  disabled: true\n- id: agent-team\n  disabled: true\n- id: spill-local\n  config:\n    root: {}\n    cleanupPeriodDays: 0\n",
        crate::tools::harness::dsh::patch(port),
        serde_json::to_string(&root.join("scratch/spill"))?
    ))
}
pub(super) fn exercise(
    sandbox: &RuntimeProbe,
    p: &Package,
    record: impl FnOnce(Launch) -> Result<()>,
    live: impl Fn() -> bool,
    running: impl FnOnce() -> Result<()>,
) -> Result<(Wire, Output, bool)> {
    if !live() || p.tool() != Tool::Dsh || p.executable().parent() != Some(sandbox.root()) {
        return Err("unbound model".into());
    }
    let mut pins = Pins::default();
    // Address syntax for the SDK only. The child has no network capability.
    let port = 49187;
    let mut env = environment(sandbox.root())?;
    for k in ["TMP", "TEMP"] {
        env.insert(
            k.into(),
            sandbox
                .root()
                .join("scratch")
                .to_str()
                .ok_or("scratch")?
                .into(),
        );
    }
    for k in [
        "ELECTRON_RUN_AS_NODE",
        "NARB_DISABLE_NATIVE_CACHE",
        "NARB_DISABLE_LOCAL_BUILD",
        "DSH_TELEMETRY_DISABLED",
    ] {
        env.insert(k.into(), "1".into());
    }
    let entry = p.script().and_then(Path::to_str).ok_or("entry")?;
    let (name, pipe) = sandbox.model_pipe()?;
    let root = sandbox.root();
    let plugin = root.join("transport.cjs");
    let script = format!(
        r#"const {{createRequire}}=require('node:module')
{{
 const {{Agent,setGlobalDispatcher}}=createRequire({})("undici")
 const agent=new Agent({{socketPath:{},pipelining:0,connections:1}})
 setGlobalDispatcher(agent)
}}"#,
        serde_json::to_string(entry)?,
        serde_json::to_string(&name)?
    );
    let home = root.join("scratch").join("model");
    let profile = home.join("profiles/headless");
    fs::create_dir_all(&profile)?;
    env.insert("DSH_HOME".into(), home.to_str().ok_or("home")?.into());
    let patch = ephemeral(root, port)?;
    let prelude = plugin.to_str().ok_or("transport")?.to_owned();
    let mut argv = vec![
        "--expose-internals",
        "--preserve-symlinks-main",
        "--preserve-symlinks",
        "--require",
        &prelude,
        entry,
    ];
    argv.extend_from_slice(DSH);
    let content = format!("version: 1\nrefs:\n  DEEPSEEK_API_KEY: {MARKER}\n");
    for (path, bytes) in [
        (plugin, script),
        (profile.join("cordis.patch.yml"), patch),
        (home.join(".credentials.yaml"), content),
    ] {
        File::create_new(&path)?.write_all(bytes.as_bytes())?;
        pins.file(&path, &format!("{:x}", Sha256::digest(bytes.as_bytes())))?;
    }
    let pid = Cell::new(0);
    let model = RefCell::new(Channel {
        pipe,
        data: Vec::new(),
        reply: None,
        port,
    });
    let failure = RefCell::new(None);
    let active = Cell::new(false);
    let out = Run {
        single_process: true,
        image: p.executable(),
        env,
        args: &argv,
        input: INPUT,
        cwd: &root.join("work"),
        timeout: Duration::from_secs(22),
    }
    .launch(
        |id| {
            pid.set(id.pid);
            p.recheck()?;
            record(id)
        },
        || {
            if !live() || failure.borrow().is_some() {
                return false;
            }
            if active.get()
                && let Err(e) = model.borrow_mut().pump(pid.get(), &live)
            {
                *failure.borrow_mut() = Some(e);
                return false;
            }
            true
        },
        || {
            running()?;
            active.set(true);
            Ok(())
        },
        Some(sandbox),
    );
    let ch = model.into_inner();
    if let Some(e) = failure.into_inner() {
        return Err(e);
    }
    let out = out?;
    let unchanged = fs::read_dir(root.join("work"))?.next().is_none();
    Ok((ch.reply.unwrap_or_default(), out, unchanged))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(body: &str) -> String {
        format!(
            "POST /anthropic/v1/messages HTTP/1.1\r\nHost: 127.0.0.1:49187\r\nX-Api-Key: {MARKER}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn complete_single_frame_only() -> Result<()> {
        let payload = json!({"stream":true,"tools":[], "messages":[{"role":"user","content":[
            {"type":"text","text":std::str::from_utf8(INPUT)?.trim()},
            {"type":"text","text":"disposable context"}
        ]}]});
        let frame = request(&payload.to_string());
        let bytes = frame.as_bytes();
        for n in 0..bytes.len() {
            assert!(!allowed(&bytes[..n], 49187)?);
        }
        assert!(allowed(bytes, 49187)?);
        assert!(allowed(bytes, 49188).is_err());
        for invalid in [
            frame.replace("POST ", "GET "),
            frame.replace("/v1/messages", "/v1/other"),
            frame.replace("127.0.0.1", "localhost"),
            frame.replace(MARKER, "unknown"),
            frame.replace("Host:", "Transfer-Encoding: chunked\r\nHost:"),
            frame.replace("Host:", "Content-Encoding: gzip\r\nHost:"),
            frame.replace("Host:", "content-length: 1\r\nHost:"),
            frame.replace("Host:", "Authorization: Bearer extra\r\nHost:"),
            frame.replace("Host:", "X-Dsh-Auth-Token: extra\r\nHost:"),
            frame.replace("Host:", "Cookie: extra\r\nHost:"),
            frame.replace("Content-Length: ", "Content-Length: +"),
            format!("{frame}{frame}"),
            request(&payload.to_string().replacen('{', "{\"stream\":true,", 1)),
            request(&payload.to_string().replace("disposable context", MARKER)),
            "x".repeat(16385),
            request(&" ".repeat(LIMIT)),
        ] {
            assert!(allowed(invalid.as_bytes(), 49187).is_err());
        }
        for (ptr, value) in [
            ("/tools", json!([{"name":"test"}])),
            ("/stream", json!(false)),
            ("/messages/0/role", json!("assistant")),
            (
                "/messages/0/content/0/text",
                json!(format!("extra {}", std::str::from_utf8(INPUT)?)),
            ),
            ("/messages/0/content/1/type", json!("tool_use")),
        ] {
            let mut changed = payload.clone();
            *changed.pointer_mut(ptr).unwrap() = value;
            assert!(allowed(request(&changed.to_string()).as_bytes(), 49187).is_err());
        }
        Ok(())
    }
}
