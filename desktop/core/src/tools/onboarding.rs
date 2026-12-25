//! Manual project binding is only a thin, pinned invocation of `wumode init`.
//! The CLI owns Hub authorization, project lookup and the atomic config write.
use super::{
    bridge::CLIENT_SHA256,
    package::{Pins, profile},
    process::{Run, environment},
};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{path::Path, time::Duration};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Candidate {
    pub project_id: String,
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LinkResult {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_url: Option<String>,
    #[serde(default)]
    pub next: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<Candidate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_scopes: Vec<String>,
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn reply(code: u32, stdout: Vec<u8>) -> Result<LinkResult> {
    let result: LinkResult = serde_json::from_slice(&stdout).map_err(|_| "invalid init reply")?;
    if result.status.is_empty() {
        return Err("init failed without a status".into());
    }
    if code != 0 && result.next.is_empty() {
        return Err("init failed without guidance".into());
    }
    Ok(result)
}

fn run(args: &[&str], cwd: &Path, timeout: u64) -> Result<LinkResult> {
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err("invalid project directory".into());
    }
    let home = profile()?;
    let image = crate::names::cli_image(&home);
    let mut pins = Pins::default();
    pins.file(&image, CLIENT_SHA256)?;
    pins.dir(cwd)?;
    let mut env = environment(&home)?;
    // A new per-call session identity can reuse the existing shared device
    // consent. Init never creates or replaces a device.
    env.insert(
        "CODEX_THREAD_ID".into(),
        crate::model_settings::assistant::id()?,
    );
    let output = Run {
        single_process: false,
        image: &image,
        cwd,
        env,
        args,
        input: &[],
        timeout: Duration::from_secs(timeout),
    }
    .execute(|_| Ok(()), || true)?;
    reply(output.code, output.stdout)
}

/// Read the already-authorized projects the CLI can resolve for this user.
pub fn candidates(cwd: &Path) -> Result<LinkResult> {
    run(&["init", "--list"], cwd, 30)
}

/// Apply the local binding. An existing binding to another project is rejected
/// by the CLI unless `relink` is explicit. No project or access is created here.
pub fn link(cwd: &Path, project_id: Option<&str>, relink: bool) -> Result<LinkResult> {
    if relink && project_id.is_none() {
        return Err("relink requires a project".into());
    }
    if let Some(id) = project_id
        && !uuid(id)
    {
        return Err("invalid project".into());
    }
    let mut args = vec!["init", "--non-interactive"];
    if let Some(id) = project_id {
        args.extend(["--project-id", id]);
    }
    if relink {
        args.push("--relink");
    }
    run(&args, cwd, 45)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_structured_business_failures() {
        let raw = br#"{"status":"binding_exists","project_id":"11111111-1111-4111-8111-111111111111","next":"wumode init --project-id 22222222-2222-4222-8222-222222222222 --relink"}"#.to_vec();
        let result = reply(1, raw).unwrap();
        assert_eq!(result.status, "binding_exists");
        assert!(result.next.contains("--relink"));
        assert!(result.candidates.is_empty());
    }

    #[test]
    fn parses_candidates_without_treating_them_as_authority() {
        let raw = br#"{"status":"candidates","next":"wumode init --project-id <uuid>","candidates":[{"project_id":"11111111-1111-4111-8111-111111111111","origin":"https://hub.example","repository":"example/demo"}]}"#.to_vec();
        let result = reply(0, raw).unwrap();
        assert_eq!(
            result.candidates[0].repository.as_deref(),
            Some("example/demo")
        );
    }

    #[test]
    fn rejects_missing_guidance_and_bad_project_ids() {
        assert!(reply(1, b"{}".to_vec()).is_err());
        assert!(link(Path::new("C:/"), Some("not-a-uuid"), false).is_err());
        assert!(link(Path::new("C:/"), None, true).is_err());
    }
}
