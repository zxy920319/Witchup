//! Explicit native trust for exactly one public arithmetic check.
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

fn parse(
    tool: Tool,
    k: &Intent,
    bytes: &[u8],
    code: u32,
) -> (Outcome, Option<[u8; 32]>, Option<u8>) {
    let mut tag = None;
    let mut answer = None;
    let status = events::assess_turn(
        tool,
        bytes,
        code,
        |s| {
            if s.trim() != "42" {
                return false;
            }
            answer = s.trim().parse::<u8>().ok();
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
    ledger: &mut Ledger,
    live: impl Fn() -> bool,
    running: impl FnOnce(&Ledger) -> Result<()>,
) -> Result<bool> {
    let api = key.is_some();
    let tool = p.tool();
    if api && tool != Tool::Dsh {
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
        payload(tool),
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
    let (status, tag, value) = parse(tool, k, &out.stdout, out.code);
    let status = if tool == Tool::Codex {
        diagnostic::review(status, &diagnostic::findings(&out.stdout)?, out.diagnostic)
    } else {
        status
    };
    let accepted = matches!(status, Outcome::VerifiedSample)
        || (status == Outcome::Proposal
            && (out.diagnostic == Diagnostic::None
                || (api && tool == Tool::Dsh && out.diagnostic == Diagnostic::CatalogLoaded)));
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
    ledger.save_answer(k, tag, value.ok_or("no answer")?, live)?;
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
        execute(p, &k, key, &mut db, live, |_| {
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
    fn local_result_atomic_and_recoverable() -> Result<()> {
        let k = intent();
        let state = tempfile::tempdir()?;
        let mut db = Ledger::open(state.path())?;
        db.admit(&k, true, || true)?;
        db.record(&k, Event::Approved, k.digest, || true)?;
        db.receipt(
            &k,
            witchup_file_worker::Launch { pid: 1, created: 2 },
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
        rusqlite::Connection::open(state.path().join("witchup.db"))?
            .execute("UPDATE local_answers SET answer=43", [])?;
        assert!(db.answer(&k).is_err());
        Ok(())
    }
}
