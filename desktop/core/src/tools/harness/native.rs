//! Explicit native trust for one approved text task or public arithmetic check.
//! Never selectable by an isolated offer, shell string or arbitrary input.
use super::super::{events, process::Interrupted};
use super::*;
use crate::coordinator::Intent;
use std::{
    cell::{Cell, RefCell},
    time::Instant,
};

pub(in crate::tools) const QUESTION:&[u8]=b"Calculate 6 multiplied by 7. Respond with the integer alone, in decimal digits. Do not use any tools, files, web search, or other actions.\n";
pub(super) const AGY_INPUT:&[u8]=concat!(r#"{"event":"user","message":{"content":"Calculate 6 multiplied by 7. Respond with the integer alone, in decimal digits. Do not use any tools, files, web search, or other actions."}}"#, "\n").as_bytes();
fn payload(tool: Tool) -> &'static [u8] {
    if tool == Tool::Agy {
        AGY_INPUT
    } else {
        QUESTION
    }
}
pub(super) const AGY_ARGS: &[&str] = &[
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--disable-slash-commands",
    "--sandbox",
    "--print-timeout",
    "45s",
];
pub(in crate::tools) const DSH_ARGS: &[&str] = &[
    "--profile",
    "headless",
    "--patch",
    r"..\native.yml",
    "--json",
    "--permission-mode",
    "read-only",
    "--approval-policy",
    "ask",
    "-",
];

use super::super::process::dsh_env::LocalInput;
pub(crate) const DSH_ACCOUNT_MODEL: &str = "deepseek-flash";
pub(super) fn overlay(api: bool) -> String {
    let mut rows = String::new();
    if api {
        rows.push_str(
            "- id: llm-deepseek\n  config:\n    baseURL: 'https://api.deepseek.com/anthropic'\n",
        );
        rows.push_str(
            "- id: spill-local\n  config:\n    root: ../temp/spill\n    cleanupPeriodDays: 0\n",
        );
    } else {
        for id in ["credentials", "authorization", "deepseek-account"] {
            rows.push_str(&format!("- id: {id}\n  disabled: false\n"))
        }
        // The headless profile defaults to the API-key route. A stored account
        // sign-in is a different provider: name it explicitly or a clean
        // overlay still fails with "authentication" before any model call.
        rows.push_str(&format!(
            "- id: agent-default-model\n  config:\n    provider: deepseek-account\n    model: {DSH_ACCOUNT_MODEL}\n",
        ));
    }
    for id in dsh::DISABLE.iter().copied().chain([
        "session-persistence-jsonl",
        "session-checkpoint-policy",
        "agent-team",
    ]) {
        rows.push_str(&format!("- id: {id}\n  disabled: true\n"))
    }
    rows
}
/// One worktree task through the pinned DSH account route. File, search,
/// PowerShell and job tools stay mounted; remote, plugin, skill, web and
/// telemetry rows do not. The caller selects workspace-write explicitly.
pub(super) fn write_overlay() -> String {
    const KEEP: &[&str] = &[
        "tool-pwsh",
        "tool-jobs",
        "tool-fs",
        "tool-fs-search",
        "tool-todo",
    ];
    let mut rows = String::from(
        "- id: credentials\n  disabled: false\n- id: authorization\n  disabled: false\n- id: deepseek-account\n  disabled: false\n- id: agent-default-model\n  config:\n    provider: deepseek-account\n    model: deepseek-flash\n",
    );
    for id in dsh::DISABLE
        .iter()
        .copied()
        .filter(|id| !KEEP.contains(id))
        .chain(["session-checkpoint-policy", "agent-team"])
    {
        rows.push_str(&format!("- id: {id}\n  disabled: true\n"))
    }
    rows
}
pub fn input(tool: Tool) -> Result<[u8; 32]> {
    commitment(tool, false)
}
pub fn dsh_api_input() -> Result<[u8; 32]> {
    commitment(Tool::Dsh, true)
}
pub(in crate::tools) fn commitment(tool: Tool, api: bool) -> Result<[u8; 32]> {
    if api && tool != Tool::Dsh {
        return Err("only DSH supports API transfer".into());
    }
    let mut h = Sha256::new();
    h.update(b"native-calculation-v1");
    if api {
        h.update(b"official-dsh-catalog-receipt-v1");
    }
    match tool {
        Tool::Dsh => {
            h.update(DSH_ARGS.join("\0"));
            h.update(overlay(api))
        }
        Tool::Agy => h.update(AGY_ARGS.join("\0")),
        Tool::Codex => h.update(codex_args().join("\0")),
        _ => return Err("unsupported native tool".into()),
    }
    h.update(payload(tool));
    Ok(h.finalize().into())
}

const PREFIX: &str = "Single text-only task. No tools, commands, files, web, extensions or side effects. Return only one JSON object with exactly two fields: status (ok or refused) and answer (the complete final string). If unable, unsafe or requiring actions, set status to refused. Task follows:\n";
pub struct Task {
    tool: Tool,
    wire: Vec<u8>,
}
impl Task {
    pub fn new(tool: Tool, text: &str) -> Result<Self> {
        if !matches!(tool, Tool::Dsh | Tool::Codex | Tool::Agy)
            || text.len() > 1500
            || text.trim().is_empty()
            || text.chars().any(|c| {
                c.is_control() && !matches!(c, '\n' | '\t')
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
        {
            return Err("invalid text task".into());
        }
        let prompt = format!("{PREFIX}{text}");
        let mut wire = if tool == Tool::Agy {
            serde_json::to_vec(&serde_json::json!({"event":"user","message":{"content":prompt}}))?
        } else {
            prompt.into_bytes()
        };
        wire.push(b'\n');
        if wire.len() > 2048 {
            return Err("encoded input too large".into());
        }
        Ok(Self { tool, wire })
    }
    pub fn digest(&self) -> Result<[u8; 32]> {
        let mut h = Sha256::new();
        h.update(b"witchup-text-v1");
        h.update(commitment(self.tool, self.tool == Tool::Dsh)?);
        h.update(&self.wire);
        Ok(h.finalize().into())
    }
}
pub(in crate::tools) fn approved_input(t: Tool, wire: &[u8]) -> bool {
    if wire == payload(t) {
        return true;
    }
    let Some(raw) = wire.strip_suffix(b"\n") else {
        return false;
    };
    let frame;
    let message = if t == Tool::Agy {
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(raw) else {
            return false;
        };
        frame = value;
        frame["message"]["content"].as_str()
    } else {
        std::str::from_utf8(raw).ok()
    };
    message
        .and_then(|m| m.strip_prefix(PREFIX))
        .and_then(|x| Task::new(t, x).ok())
        .is_some_and(|q| q.wire == wire)
}
fn final_text(s: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Final {
        status: String,
        answer: String,
    }
    let v: Final = serde_json::from_str(s).ok()?;
    (v.status == "ok"
        && !v.answer.trim().is_empty()
        && v.answer.len() <= 65536
        && !v.answer.contains('\0'))
    .then_some(v.answer)
}

#[cfg(test)]
fn parse(
    tool: Tool,
    k: &Intent,
    bytes: &[u8],
    code: u32,
) -> (Outcome, Option<[u8; 32]>, Option<u8>) {
    let (o, t, a) = parse_final(tool, k, bytes, code, false);
    (o, t, a.and_then(|s| s.parse().ok()))
}
fn parse_final(
    tool: Tool,
    k: &Intent,
    bytes: &[u8],
    code: u32,
    text: bool,
) -> (Outcome, Option<[u8; 32]>, Option<String>) {
    let mut tag = None;
    let mut answer = None;
    let status = events::assess_turn(
        tool,
        bytes,
        code,
        |s| {
            answer = if text {
                final_text(s)
            } else {
                (s.trim() == "42").then(|| "42".to_owned())
            };
            answer.is_some()
        },
        |id| {
            let mut hash = Sha256::new();
            hash.update(k.execution);
            hash.update(k.device);
            hash.update(k.workspace);
            hash.update(k.digest);
            hash.update(id.as_bytes());
            tag = Some(hash.finalize().into());
        },
    );
    (status, tag, answer)
}

pub(crate) fn execute(
    p: &Package,
    k: &Intent,
    key: Option<LocalInput>,
    task: Option<&Task>,
    ledger: &mut Ledger,
    live: impl Fn() -> bool,
    running: impl FnOnce(&Ledger) -> Result<()>,
) -> Result<bool> {
    let api = key.is_some();
    let tool = p.tool();
    if task.is_some_and(|q| q.tool != tool || api != (tool == Tool::Dsh))
        || api && tool != Tool::Dsh
    {
        return Err("DSH approval mismatch".into());
    }
    let cap = inspect(p)?;
    if !live()
        || !cap.version
        || !cap.json
        || !cap.permission_flag
        || !cap.policy_flag
        || cap.diagnostic_bytes != 0
    {
        return Err("unreviewed native flags".into());
    }
    let mut w = Workspace::new()?;
    let args = match tool {
        Tool::Codex => {
            if !matches!(
                check_native(p)?,
                Preflight::Codex {
                    authenticated: true,
                    flags: true,
                    diag: Diagnostic::None
                }
            ) || !readonly_probe(p)?.2
            {
                return Err("native preflight unavailable".into());
            }
            codex_args()
        }
        Tool::Dsh => {
            let help = w.probe(p, &["--help"])?;
            if help.code != 0 || !std::str::from_utf8(&help.stdout)?.contains("--patch") {
                return Err("unsupported overlay".into());
            }
            let path = w.dir.path().join("native.yml");
            let patch = overlay(api);
            std::fs::write(&path, &patch)?;
            w._pins
                .file(&path, &format!("{:x}", Sha256::digest(patch.as_bytes())))?;
            DSH_ARGS.to_vec()
        }
        Tool::Agy => AGY_ARGS.to_vec(),
        _ => return Err("not enabled".into()),
    };
    p.recheck()?;
    ledger.record(k, Event::Approved, k.digest, &live)?;
    let shared = RefCell::new(&mut *ledger);
    let result = w.observed(
        p,
        &args,
        key.map_or(Access::Profile, Access::DshApi),
        task.map_or_else(|| payload(tool), |q| q.wire.as_slice()),
        (
            |child| {
                let mut db = shared.borrow_mut();
                db.receipt(k, child, p.hash(), &live)?;
                if !db.owns(k, child)? {
                    return Err("unbound launch".into());
                }
                Ok(())
            },
            &live,
            || running(&shared.borrow()),
        ),
    );
    let out = match result {
        Err(e) if e.is::<Interrupted>() => {
            let id = e.downcast_ref::<Interrupted>().unwrap().0;
            if !ledger.owns(k, id)? {
                return Err("unbound stop".into());
            }
            ledger.record(
                k,
                if live() {
                    Event::Unknown
                } else {
                    Event::Cancelled
                },
                k.digest,
                || true,
            )?;
            return Ok(false);
        }
        Err(e) if e.is::<super::super::process::ClosedInput>() => {
            ledger.record(k, Event::Unknown, k.digest, || true)?;
            if cfg!(debug_assertions) {
                eprintln!(
                    "native {tool:?} {}",
                    e.downcast_ref::<super::super::process::ClosedInput>()
                        .unwrap()
                );
            }
            return Ok(false);
        }
        other => other?,
    };
    let (status, tag, value) = parse_final(tool, k, &out.stdout, out.code, task.is_some());
    let status = if tool == Tool::Codex {
        diagnostic::review(status, &diagnostic::findings(&out.stdout)?, out.diagnostic)
    } else {
        status
    };
    let accepted = matches!(status, Outcome::VerifiedSample)
        || (status == Outcome::Proposal
            && (out.diagnostic == Diagnostic::None
                || (tool == Tool::Dsh && out.diagnostic == Diagnostic::CatalogLoaded)));
    if !accepted
        || !live()
        || std::fs::read_dir(w.dir.path().join("work"))?
            .next()
            .is_some()
    {
        ledger.record(k, Event::Unknown, k.digest, || true)?;
        if cfg!(debug_assertions) {
            eprintln!(
                "native {tool:?} status={status:?} exit={} diagnostic={:?} bytes={} frames={:?}",
                out.code,
                out.diagnostic,
                out.diagnostics,
                events::counts(&out.stdout)
            );
        }
        return Ok(false);
    }
    if api && cfg!(debug_assertions) {
        eprintln!(
            "DSH verified final and exit diagnostic={:?}",
            out.diagnostic
        );
    }
    let value = value.ok_or("no answer")?;
    if task.is_some() {
        ledger.save_text(k, tag.ok_or("missing session")?, &value, live)?
    } else {
        ledger.save_answer(k, tag, value.parse()?, live)?
    }
    Ok(true)
}
/// Local acceptance run. The same binding and operation can only retrieve
/// its stored result. A new task needs a fresh grant and request.
pub fn verify(
    p: &Package,
    b: &Binding,
    dir: &std::path::Path,
    expires: i64,
    action: Sample,
) -> Result<()> {
    let (api, cancel) = match action {
        Sample::Native => (false, false),
        Sample::NativeStop => (false, true),
        Sample::DshApi if p.tool() == Tool::Dsh => (true, false),
        _ => return Err("unsupported action".into()),
    };
    let now = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(i64::MAX, |v| v.as_secs() as i64)
    };
    if expires <= now() || expires > now().saturating_add(900) {
        return Err("outside approval window".into());
    }
    b.reconcile()?;
    let digest = Sha256::digest([commitment(p.tool(), api)?, p.hash()].concat()).into();
    let k = b.fixture(p.tool(), action, digest, expires)?;
    let mut db = Ledger::open(dir)?;
    let started = Cell::new(None::<Instant>);
    let live = || {
        now() < expires
            && !dir.join("cancel").try_exists().unwrap_or(true)
            && !(cancel
                && started
                    .get()
                    .is_some_and(|t| t.elapsed() >= Duration::from_millis(380)))
    };
    let fresh = match db.admit(&k, true, live)? {
        Admission::New => true,
        Admission::Existing(_) => false,
        Admission::Wait => return Err("busy".into()),
    };
    if fresh {
        let key = api.then(LocalInput::take).transpose()?;
        execute(p, &k, key, None, &mut db, live, |_| {
            b.reconcile()?;
            started.set(Some(Instant::now()));
            Ok(())
        })?;
    }
    drop(db);
    b.reconcile()?;
    let mut db = Ledger::open(dir)?;
    let phase = db.existing(&k)?.ok_or("lost record")?;
    if !matches!(db.admit(&k, true, || true)?, Admission::Existing(_)) {
        return Err("duplicate".into());
    }
    let result = db.answer(&k)?;
    println!(
        "{:?} fresh={fresh} phase={phase} reloaded={result:?} receipts={} duplicate=existing",
        p.tool(),
        db.pending(&k)?.len()
    );
    if (cancel && phase == "cancelled" && result.is_none())
        || (!cancel && result == Some((true, 42)))
    {
        Ok(())
    } else {
        Err("not verified".into())
    }
}
#[cfg(all(debug_assertions, feature = "native-pair-test"))]
pub fn concurrent_native_cancel() -> Result<()> {
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    };
    use std::time::Duration;
    fn intent() -> Intent {
        Intent {
            execution: [1; 16],
            device: [2; 16],
            request: [3; 16],
            snapshot: [4; 16],
            workspace: [5; 32],
            digest: [6; 32],
            lease: 1,
            expires: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64
                + 180,
        }
    }
    if crate::names::env_var("WUMODE_TEST_NATIVE_PAIR", "WITCHUP_TEST_NATIVE_PAIR").as_deref() != Ok("codex-agy") {
        return Err("consent required".into());
    }
    let state = tempfile::tempdir()?;
    let _init = Ledger::open(state.path())?;
    let started = AtomicUsize::new(0);
    let release = std::sync::OnceLock::<Instant>::new();
    let outcomes = Mutex::new(Vec::new());
    assert!(crate::tools::proposal::pool(2, 2, |i| {
        let run = || -> Result<()> {
            let tool = [Tool::Codex, Tool::Agy][i];
            let task = Task::new(
                tool,
                [
                    "Write one short sentence about a maple tree.",
                    "Write four short lines about mountains.",
                ][i],
            )?;
            let package = crate::tools::Registry::default().reviewed(tool, true)?;
            let mut k = intent();
            k.execution[0] += i as u8;
            k.request[0] += i as u8;
            k.workspace[0] += i as u8;
            k.digest = task.digest()?;
            let mut db = Ledger::open(state.path())?;
            assert_eq!(
                db.admit(&k, true, || true)?,
                crate::coordinator::Admission::New
            );
            let live = || {
                i == 0
                    || release
                        .get()
                        .is_none_or(|t| t.elapsed() < Duration::from_millis(650))
            };
            let ok = execute(&package, &k, None, Some(&task), &mut db, live, |ledger| {
                if ledger.pending(&k)?.len() != 3 {
                    return Err("no launch receipt".into());
                }
                started.fetch_add(1, SeqCst);
                let wait = Instant::now();
                while started.load(SeqCst) < 2 {
                    if wait.elapsed() > Duration::from_secs(22) {
                        return Err("peer unavailable".into());
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                release.get_or_init(Instant::now);
                Ok(())
            })?;
            let mut reopened = Ledger::open(state.path())?;
            let events = reopened.pending(&k)?;
            eprintln!(
                "native {tool:?} elapsed_ms={} terminal={:?}",
                release.get().unwrap().elapsed().as_millis(),
                events.last().map(|e| &e.1)
            );
            if i == 0 {
                assert!(ok && !reopened.full_text(&k)?.trim().is_empty());
            } else {
                assert!(!ok && events.last().is_some_and(|e| e.1 == "stopped"));
                assert_eq!(
                    reopened.admit(&k, true, || true)?,
                    crate::coordinator::Admission::Existing("cancelled".into())
                );
                assert!(reopened.full_text(&k).is_err());
            }
            Ok(())
        };
        let result = run();
        outcomes.lock().unwrap().push(result);
    }));
    for r in outcomes.into_inner().unwrap() {
        r?
    }
    assert_eq!(started.load(SeqCst), 2);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_dsh_api_contract() {
        assert_ne!(
            input(Tool::Dsh).unwrap(),
            commitment(Tool::Dsh, true).unwrap()
        );
        for t in [
            Tool::Codex,
            Tool::Agy,
            Tool::Claude,
            Tool::Gemini,
            Tool::OpenCode,
        ] {
            assert!(commitment(t, true).is_err());
        }
        let profile = overlay(true);
        assert!(profile.contains("https://api.deepseek.com/anthropic"));
        assert!(!profile.contains("disabled: false") && !profile.contains("API_KEY"));
        for id in dsh::DISABLE {
            assert!(profile.contains(&format!("id: {id}\n  disabled: true")));
        }
        // A restored account sign-in is not the API-key route: without the
        // provider override the headless default still asks for an API key.
        let account = overlay(false);
        assert!(account.contains("provider: deepseek-account\n    model: deepseek-flash"));
        let write = write_overlay();
        assert!(write.contains("provider: deepseek-account\n    model: deepseek-flash"));
        for id in ["tool-pwsh", "tool-jobs", "tool-fs", "tool-fs-search", "tool-todo"] {
            assert!(!write.contains(&format!("- id: {id}\n  disabled: true")));
        }
        for id in ["tool-web", "typert-gateway", "remote-access", "agent-instructions"] {
            assert!(write.contains(&format!("- id: {id}\n  disabled: true")));
        }
    }
    fn intent() -> Intent {
        Intent {
            execution: [1; 16],
            device: [2; 16],
            request: [3; 16],
            snapshot: [4; 16],
            workspace: [5; 32],
            digest: [6; 32],
            lease: 1,
            expires: i64::MAX,
        }
    }
    #[test]
    fn bind_to_owned_session_or_reject() {
        let dsh=b"{\"type\":\"session\",\"sessionId\":\"one\"}\n{\"type\":\"final\",\"sessionId\":\"one\",\"text\":\"42\",\"reason\":{\"kind\":\"completed\"}}\n";
        let mut k = intent();
        let (s, tag, value) = parse(Tool::Dsh, &k, dsh, 0);
        assert_eq!((s, value), (Outcome::Proposal, Some(42)));
        k.execution[0] += 1;
        assert_ne!(parse(Tool::Dsh, &k, dsh, 0).1, tag);
        let changed = std::str::from_utf8(dsh).unwrap().replacen("one", "two", 1);
        assert_eq!(
            parse(Tool::Dsh, &k, changed.as_bytes(), 0).0,
            Outcome::Unknown
        );
        assert_eq!(parse(Tool::Dsh, &k, dsh, 1).0, Outcome::ExitFailure);
        assert_eq!(
            parse(Tool::Dsh, &k, &dsh[..dsh.len() - 1], 0).0,
            Outcome::Partial
        );
    }
    #[test]
    fn text_contract_rejects_extra_frames_and_partial_answers() -> Result<()> {
        for tool in [Tool::Codex, Tool::Dsh, Tool::Agy] {
            let task = Task::new(tool, "中文\n\"quoted\"")?;
            assert!(approved_input(tool, &task.wire));
            assert!(!approved_input(tool, &task.wire.repeat(2)) || tool != Tool::Agy);
            assert_ne!(task.digest()?, Task::new(tool, "changed")?.digest()?);
            for bad in [" ", "bad\0", "bad\u{202e}", &"a".repeat(1501)] {
                assert!(Task::new(tool, bad).is_err())
            }
        }
        for bad in [
            r#"{"status":"refused","answer":"sorry"}"#,
            r#"{"status":"ok","answer":"a","answer":"b"}"#,
            r#"{"status":"ok","answer":"a","reasoning":"x"}"#,
            "{}",
            "broken",
        ] {
            assert!(final_text(bad).is_none())
        }
        assert_eq!(
            final_text(r#"{"status":"ok","answer":" 中文\nend "}"#).as_deref(),
            Some(" 中文\nend ")
        );
        Ok(())
    }
    #[test]
    fn protected_text_atomic_and_bound() -> Result<()> {
        let k = intent();
        let state = tempfile::tempdir()?;
        let mut db = Ledger::open(state.path())?;
        db.admit(&k, true, || true)?;
        db.record(&k, Event::Approved, k.digest, || true)?;
        db.receipt(
            &k,
            wumode_file_worker::Launch { pid: 2, created: 3 },
            k.digest,
            || true,
        )?;
        let answer = "中文 😀\n<code>  ".repeat(512);
        let live = Cell::new(true);
        assert!(
            db.save_text(&k, [4; 32], &answer, || live.replace(false))
                .is_err()
        );
        assert_eq!(db.pending(&k)?.len(), 3);
        db.save_text(&k, [4; 32], &answer, || true)?;
        drop(db);
        let db = Ledger::open(state.path())?;
        assert_eq!(db.full_text(&k)?, answer);
        assert_eq!(db.pending(&k)?.len(), 5);
        let conn = rusqlite::Connection::open(state.path().join("wumode.db"))?;
        let sealed: Vec<u8> = conn.query_row("SELECT sealed FROM final_text", [], |r| r.get(0))?;
        assert!(!sealed.windows(6).any(|w| w == "中文".as_bytes()));
        conn.execute("UPDATE final_text SET session_tag=zeroblob(32)", [])?;
        assert!(db.full_text(&k).is_err());
        Ok(())
    }
    #[test]
    fn local_result_atomic_and_recoverable() -> Result<()> {
        let k = intent();
        let state = tempfile::tempdir()?;
        let mut db = Ledger::open(state.path())?;
        db.admit(&k, true, || true)?;
        db.record(&k, Event::Approved, k.digest, || true)?;
        db.receipt(
            &k,
            wumode_file_worker::Launch { pid: 1, created: 2 },
            k.digest,
            || true,
        )?;
        let live = Cell::new(true);
        assert!(
            db.save_answer(&k, None, 42, || live.replace(false))
                .is_err()
        );
        assert_eq!(db.pending(&k)?.len(), 3);
        assert_eq!(db.answer(&k)?, None);
        db.save_answer(&k, None, 42, || true)?;
        drop(db);
        let mut db = Ledger::open(state.path())?;
        assert_eq!(db.answer(&k)?, Some((false, 42)));
        assert!(db.save_answer(&k, None, 42, || true).is_err());
        let mut other = k;
        other.request[0] += 1;
        assert_eq!(db.answer(&other)?, None);
        rusqlite::Connection::open(state.path().join("wumode.db"))?
            .execute("UPDATE local_answers SET answer=43", [])?;
        assert!(db.answer(&k).is_err());
        Ok(())
    }
}
