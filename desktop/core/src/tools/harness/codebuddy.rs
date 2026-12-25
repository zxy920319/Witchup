//! PATH-detected CodeBuddy CLI adapter. Unlike the pinned tools below, this
//! route has no reviewed package hash: it resolves only the fixed `codebuddy`
//! command name from the user profile's npm global directory and never accepts
//! an executable path from IPC.

use super::super::process::{Diagnostic, Run, environment};
use crate::{Result, tools::package::profile};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const HELP_ARGS: [&str; 4] = ["/d", "/s", "/c", "codebuddy --help"];
const MAX_PROMPT: usize = 131072;

fn command_host() -> Result<PathBuf> {
    let root = std::env::var("SYSTEMROOT").map_err(|_| "no system root")?;
    let cmd = PathBuf::from(root).join(r"System32\cmd.exe");
    if !cmd.is_file() {
        return Err("no command host".into());
    }
    Ok(cmd)
}

fn command_env(temp: &Path, session: &str) -> Result<BTreeMap<String, String>> {
    let home = profile()?;
    let mut env = environment(&home)?;
    let npm = home.join(r"AppData\Roaming\npm");
    let system = &env["SYSTEMROOT"];
    env.insert(
        "PATH".into(),
        format!(
            r"{};{};{}\System32;{}\Program Files\nodejs;{}\Microsoft\WindowsApps",
            env["PATH"],
            npm.display(),
            system,
            system,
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

fn fixed_command(parts: &[&str]) -> Result<String> {
    let mut cmd = String::from("codebuddy");
    for part in parts {
        if part.is_empty()
            || part.contains(['"', '\0', '\r', '\n', '|', '&', '<', '>', '^', '%'])
        {
            return Err("invalid CodeBuddy argument".into());
        }
        cmd.push(' ');
        cmd.push_str(part);
    }
    Ok(cmd)
}

fn answer(bytes: &[u8]) -> Result<(String, String)> {
    let text = std::str::from_utf8(bytes)?.trim();
    let v: serde_json::Value = serde_json::from_str(text).map_err(|_| "invalid CodeBuddy output")?;
    if v.get("is_error") == Some(&serde_json::Value::Bool(true)) || v.get("error").is_some() {
        return Err("invalid CodeBuddy response".into());
    }
    let session = v
        .get("session_id")
        .or_else(|| v.get("sessionId"))
        .and_then(|s| s.as_str())
        .ok_or("no CodeBuddy session")?
        .to_owned();
    let answer = v
        .get("result")
        .or_else(|| v.get("text"))
        .and_then(|s| s.as_str())
        .or_else(|| {
            v.get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_str())
        })
        .ok_or("missing CodeBuddy answer")?
        .to_owned();
    if answer.trim().is_empty() {
        return Err("empty CodeBuddy answer".into());
    }
    Ok((session, answer))
}

fn json_answer(bytes: &[u8]) -> Result<String> {
    let (_, text) = answer(bytes)?;
    super::unique_json_object(&text).map_err(|_| "invalid CodeBuddy response".into())
}

/// True only when the fixed `codebuddy` command is present on PATH and
/// advertises the headless switches this adapter uses. The account is verified
/// by the first turn.
pub fn codebuddy_available() -> Result<bool> {
    let host = command_host()?;
    let temp = tempfile::tempdir()?;
    let session = session_id("codebuddy --help");
    let env = command_env(temp.path(), &session)?;
    let out = Run {
        single_process: false,
        image: &host,
        args: &HELP_ARGS,
        cwd: temp.path(),
        env,
        input: b"",
        timeout: Duration::from_secs(30),
    }
    .observed(|_| Ok(()), || true, || Ok(()), None)?;
    Ok(out.code == 0
        && out.codebuddy_flags
        && matches!(out.diagnostic, Diagnostic::None | Diagnostic::RuntimeWarning))
}

/// One worktree turn on the PATH-detected CodeBuddy CLI route.
/// The prompt is delivered on stdin; the command line only holds fixed flags.
pub(crate) fn codebuddy_turn(
    root: &Path,
    session: Option<&str>,
    prompt: &str,
    record: impl FnOnce(wumode_file_worker::Launch) -> Result<()>,
    live: impl Fn() -> bool,
) -> Result<(String, String)> {
    if prompt.len() > MAX_PROMPT
        || prompt.is_empty()
        || session.is_some_and(|s| !session_uuid(s))
        || !live()
    {
        return Err("invalid CodeBuddy request".into());
    }
    let id = session
        .map(str::to_owned)
        .unwrap_or_else(|| session_id(&format!("{}:{}", root.display(), prompt)));
    let mut parts = vec!["-p", "--output-format", "json", "--permission-mode", "bypassPermissions"];
    if session.is_some() {
        parts.extend(["--resume", &id]);
    }
    parts.extend(["--session-id", &id]);
    let command = fixed_command(&parts)?;
    let args = ["/d", "/s", "/c", command.as_str()];
    let temp = tempfile::tempdir()?;
    let env = command_env(temp.path(), &id)?;
    let out = Run {
        single_process: false,
        image: &command_host()?,
        args: &args,
        cwd: root,
        env,
        input: prompt.as_bytes(),
        timeout: Duration::from_secs(600),
    }
    .development_turn(record, &live)?;
    if out.code != 0 || !live() {
        return Err("CodeBuddy did not complete".into());
    }
    let (reported, text) = answer(&out.stdout)?;
    if session.is_some_and(|want| want != reported) {
        return Err("session changed".into());
    }
    Ok((id, text))
}

/// One approved local worktree task through the CodeBuddy CLI route.
pub(crate) fn codebuddy_edit_checkout(
    root: &Path,
    task: &str,
    live: impl Fn() -> bool,
) -> Result<(String, String)> {
    let prompt = format!(
        "Work only in this checkout. Do not commit or push. Return a short report of what changed and how you checked it.\n{task}\n"
    );
    codebuddy_turn(root, None, &prompt, |_| Ok(()), live)
}

/// One read-only JSON answer on the PATH-detected CodeBuddy CLI route.
pub(crate) fn codebuddy_json(prompt: &str, active: impl Fn() -> bool) -> Result<String> {
    if !active() || prompt.is_empty() || prompt.len() > MAX_PROMPT {
        return Err("invalid request".into());
    }
    let workspace = super::Workspace::new()?;
    let id = session_id(&format!("analysis:{prompt}"));
    let command = fixed_command(&[
        "-p",
        "--output-format",
        "json",
        "--permission-mode",
        "plan",
        "--max-turns",
        "1",
        "--tools",
        "",
        "--session-id",
        &id,
    ])?;
    let args = ["/d", "/s", "/c", command.as_str()];
    let env = command_env(workspace.dir.path().join("temp").as_path(), &id)?;
    let out = Run {
        single_process: false,
        image: &command_host()?,
        args: &args,
        cwd: &workspace.dir.path().join("work"),
        env,
        input: prompt.as_bytes(),
        timeout: Duration::from_secs(90),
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
    json_answer(&out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codebuddy_session_ids_are_stable_uuids() {
        let id = session_id("seed");
        assert!(session_uuid(&id));
        assert_ne!(id, session_id("other seed"));
    }

    #[test]
    fn codebuddy_command_rejects_shell_metacharacters() {
        assert!(fixed_command(&["-p", "--session-id", "abc"]).is_ok());
        assert!(fixed_command(&["-p", "& calc"]).is_err());
        assert!(fixed_command(&[""]).is_err());
    }

    #[test]
    fn codebuddy_envelope_extracts_one_json_object() {
        let raw = br#"{"is_error":false,"session_id":"11111111-1111-4111-8111-111111111111","result":"{\"ok\":true}"}"#;
        assert_eq!(
            json_answer(raw).unwrap(),
            "{\"ok\":true}"
        );
        let bad = br#"{"is_error":true,"session_id":"11111111-1111-4111-8111-111111111111","result":"x"}"#;
        assert!(json_answer(bad).is_err());
    }
}
