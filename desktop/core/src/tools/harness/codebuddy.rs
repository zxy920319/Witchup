//! PATH-detected CodeBuddy CLI adapter. Unlike the pinned tools below, this
//! route has no reviewed package hash: it resolves only the fixed CodeBuddy
//! entry script from the user profile's npm global directory and the local
//! Node runtime, and never accepts an executable path from IPC.

use super::super::process::{Diagnostic, Run, environment};
use crate::{Result, tools::package::profile};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_PROMPT: usize = 131072;

/// The npm shim runs `node <package>/bin/codebuddy`, so this adapter launches
/// the same pair directly. That keeps every argument exact, including the empty
/// `--tools ""` value that a shell wrapper cannot pass through.
fn launcher() -> Result<(PathBuf, PathBuf)> {
    let home = profile()?;
    let script =
        home.join(r"AppData\Roaming\npm\node_modules\@tencent-ai\codebuddy-code\bin\codebuddy");
    if !script.is_file() {
        return Err("CodeBuddy CLI not found".into());
    }
    let program_files =
        std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    for node in [
        home.join(r"AppData\Roaming\npm\node.exe"),
        PathBuf::from(program_files).join(r"nodejs\node.exe"),
    ] {
        if node.is_file() {
            return Ok((node, script));
        }
    }
    Err("no Node runtime for CodeBuddy".into())
}

fn command_env(temp: &Path, session: &str, node: &Path) -> Result<BTreeMap<String, String>> {
    let home = profile()?;
    let mut env = environment(&home)?;
    let npm = home.join(r"AppData\Roaming\npm");
    let system = env["SYSTEMROOT"].clone();
    env.insert(
        "PATH".into(),
        format!(
            r"{};{};{}\System32;{};{}\Microsoft\WindowsApps",
            env["PATH"],
            npm.display(),
            system,
            node.parent().ok_or("invalid node location")?.display(),
            env["LOCALAPPDATA"]
        ),
    );
    let temp = temp.to_str().ok_or("invalid temp")?;
    env.insert("TMP".into(), temp.into());
    env.insert("TEMP".into(), temp.into());
    env.insert("CODEBUDDY_SESSION_ID".into(), session.into());
    Ok(env)
}

fn session_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn session_id(seed: &str) -> String {
    let mut h = Sha256::new();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    h.update(nanos.to_be_bytes());
    h.update(std::process::id().to_be_bytes());
    h.update(seed.as_bytes());
    let digest = h.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// The headless CLI reports a missing account on stdout with exit code 0, so
/// the envelope check alone would report a parse failure instead of the cause.
fn signed_out(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    text.trim_start().starts_with("authentication required")
        || text.trim_start().starts_with("please use /login")
}

/// The documented `--output-format json` envelope is one `result` object.
fn answer(bytes: &[u8]) -> Result<(String, String)> {
    crate::unique::check(bytes).map_err(|_| "ambiguous result")?;
    let text = std::str::from_utf8(bytes)?.trim();
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|_| "invalid CodeBuddy output")?;
    if v.get("type").and_then(|t| t.as_str()) != Some("result")
        || v.get("subtype").and_then(|s| s.as_str()) != Some("success")
        || v.get("is_error").and_then(|e| e.as_bool()) != Some(false)
    {
        return Err("invalid CodeBuddy response".into());
    }
    let session = v
        .get("session_id")
        .and_then(|s| s.as_str())
        .ok_or("no CodeBuddy session")?
        .to_owned();
    let answer = v
        .get("result")
        .and_then(|s| s.as_str())
        .ok_or("missing CodeBuddy answer")?
        .to_owned();
    if !session_uuid(&session) || answer.trim().is_empty() {
        return Err("invalid CodeBuddy response".into());
    }
    Ok((session, answer))
}

fn json_answer(bytes: &[u8], expected: &str) -> Result<String> {
    let (_, text) = super::expected_session(answer(bytes)?, Some(expected))?;
    super::unique_json_object(&text).map_err(|_| "invalid CodeBuddy response".into())
}

/// True only when the fixed CodeBuddy entry script and its Node runtime are
/// present and the CLI advertises the headless switches this adapter uses.
/// The account is verified by the first turn.
pub fn codebuddy_available() -> Result<bool> {
    let (node, script) = launcher()?;
    let temp = tempfile::tempdir()?;
    let session = session_id("codebuddy --help");
    let env = command_env(temp.path(), &session, &node)?;
    let owned = [script.to_str().ok_or("invalid script")?, "--help"];
    let out = Run {
        single_process: false,
        image: &node,
        args: &owned,
        cwd: temp.path(),
        env,
        input: b"",
        timeout: Duration::from_secs(60),
    }
    .observed(|_| Ok(()), || true, || Ok(()), None)?;
    Ok(out.code == 0
        && out.codebuddy_flags
        && matches!(
            out.diagnostic,
            Diagnostic::None | Diagnostic::RuntimeWarning
        ))
}

/// One worktree turn on the PATH-detected CodeBuddy CLI route.
/// The prompt is delivered on stdin; the command line only holds fixed flags
/// and the requested session id.
pub(crate) fn codebuddy_turn(
    root: &Path,
    session: Option<&str>,
    prompt: &str,
    record: impl FnOnce(wumode_file_worker::Launch) -> Result<()>,
    live: impl Fn() -> bool,
) -> Result<(String, String)> {
    if prompt.is_empty()
        || prompt.len() > MAX_PROMPT
        || session.is_some_and(|s| !session_uuid(s))
        || !live()
    {
        return Err("invalid CodeBuddy request".into());
    }
    let (node, script) = launcher()?;
    let id = session
        .map(str::to_owned)
        .unwrap_or_else(|| session_id(&format!("{}:{}", root.display(), prompt)));
    // `--resume` selects an existing conversation; `--session-id` creates one.
    // The CLI treats both as session selection, so never pass them together.
    let selection = if session.is_some() {
        ["--resume", id.as_str()]
    } else {
        ["--session-id", id.as_str()]
    };
    let owned = [
        script.to_str().ok_or("invalid script")?,
        "--print",
        "--output-format",
        "json",
        "--permission-mode",
        "bypassPermissions",
        selection[0],
        selection[1],
    ];
    let temp = tempfile::tempdir()?;
    let env = command_env(temp.path(), &id, &node)?;
    let out = Run {
        single_process: false,
        image: &node,
        args: &owned,
        cwd: root,
        env,
        input: prompt.as_bytes(),
        timeout: Duration::from_secs(600),
    }
    .development_turn(record, &live)?;
    if out.code != 0 || !live() {
        return Err("CodeBuddy did not complete".into());
    }
    if signed_out(&out.stdout) {
        return Err("CodeBuddy is not signed in".into());
    }
    let (reported, text) = answer(&out.stdout)?;
    if reported != id {
        return Err("session changed".into());
    }
    Ok((id, text))
}

/// One approved local worktree task through the CodeBuddy CLI route.
pub(crate) fn codebuddy_edit_checkout(
    root: &Path,
    task: &str,
    record: impl FnOnce(wumode_file_worker::Launch) -> Result<()>,
    live: impl Fn() -> bool,
) -> Result<(String, String)> {
    let prompt = format!(
        "Work only in this checkout. Do not commit or push. Return a short report of what changed and how you checked it.\n{task}\n"
    );
    codebuddy_turn(root, None, &prompt, record, live)
}

/// One read-only JSON answer on the PATH-detected CodeBuddy CLI route.
pub(crate) fn codebuddy_json(prompt: &str, active: impl Fn() -> bool) -> Result<String> {
    if !active() || prompt.is_empty() || prompt.len() > MAX_PROMPT {
        return Err("invalid request".into());
    }
    let (node, script) = launcher()?;
    let workspace = super::Workspace::new()?;
    let id = session_id(&format!("analysis:{prompt}"));
    let owned = [
        script.to_str().ok_or("invalid script")?,
        "--print",
        "--output-format",
        "json",
        "--permission-mode",
        "plan",
        "--max-turns",
        "1",
        "--tools",
        "",
        "--session-id",
        id.as_str(),
    ];
    let env = command_env(&workspace.dir.path().join("temp"), &id, &node)?;
    let out = Run {
        single_process: false,
        image: &node,
        args: &owned,
        cwd: &workspace.dir.path().join("work"),
        env,
        input: prompt.as_bytes(),
        timeout: Duration::from_secs(120),
    }
    .observed(|_| Ok(()), &active, || Ok(()), None)?;
    if !active()
        || out.code != 0
        || matches!(
            out.diagnostic,
            Diagnostic::Authentication
                | Diagnostic::Permissions
                | Diagnostic::Sandbox
                | Diagnostic::Arguments
                | Diagnostic::CatalogLoaded
                | Diagnostic::PackageIdentity
                | Diagnostic::SkillConflict
        )
    {
        return Err(format!("invalid CodeBuddy response: {:?}", out.diagnostic).into());
    }
    if signed_out(&out.stdout) {
        return Err("CodeBuddy is not signed in".into());
    }
    json_answer(&out.stdout, &id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codebuddy_session_ids_are_unique_uuids() {
        let id = session_id("seed");
        assert!(session_uuid(&id));
        assert_ne!(id, session_id("other seed"));
    }

    #[test]
    fn codebuddy_envelope_requires_a_successful_result() {
        let expected = "11111111-1111-4111-8111-111111111111";
        let ok = br#"{"type":"result","subtype":"success","is_error":false,"session_id":"11111111-1111-4111-8111-111111111111","result":"{\"ok\":true}"}"#;
        assert!(json_answer(ok, "22222222-2222-4222-8222-222222222222").is_err());
        assert!(!signed_out(br#"{"result":"Authentication required"}"#));
        assert_eq!(json_answer(ok, expected).unwrap(), "{\"ok\":true}");
        let failed = br#"{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"11111111-1111-4111-8111-111111111111","result":"x"}"#;
        assert!(json_answer(failed, expected).is_err());
        let missing = br#"{"type":"result","subtype":"success","is_error":false,"result":"x"}"#;
        assert!(json_answer(missing, expected).is_err());
        let short_session = br#"{"type":"result","subtype":"success","is_error":false,"session_id":"nope","result":"x"}"#;
        assert!(json_answer(short_session, expected).is_err());
    }

    #[test]
    fn codebuddy_signed_out_output_is_recognised() {
        let notice =
            b"Authentication required. Please use /login command to sign in to your account\n";
        assert!(signed_out(notice));
        assert!(answer(notice).is_err());
        assert!(!signed_out(
            br#"{"type":"result","subtype":"success","is_error":false,"session_id":"11111111-1111-4111-8111-111111111111","result":"ok"}"#
        ));
    }
}
