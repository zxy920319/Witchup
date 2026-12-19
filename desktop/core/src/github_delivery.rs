//! Opt-in GitHub evidence. The supplied PR URL is the only external locator.
//! No checkout path, local object IDs, repository config or session is sent.
use super::*;
use std::{
    io::Read,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
const GH: &str = r"C:\Program Files\GitHub CLI\gh.exe";
const PR: &str = "[.number,.base.repo.full_name,.base.ref,.head.sha,.merged,.merge_commit_sha,.state,.draft] | @json";

pub struct PullRequest {
    repo: String,
    number: u64,
}
#[derive(serde::Serialize)]
pub struct RemoteEvidence {
    pub state: &'static str,
    pub target: String,
    pub head: String,
    pub merge: Option<String>,
    pub included: Option<bool>,
}
fn component(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn valid_oid(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) && s.bytes().any(|b| b != b'0')
}
impl PullRequest {
    pub fn parse(input: &str) -> Result<Self> {
        let parts: Vec<_> = input
            .strip_prefix("https://github.com/")
            .ok_or("github URL")?
            .split('/')
            .collect();
        let [owner, repo, "pull", id] = parts.as_slice() else {
            return Err("pull URL".into());
        };
        let number = id.parse::<u64>()?;
        if !component(owner) || !component(repo) || number == 0 || number.to_string() != *id {
            return Err("invalid PR".into());
        }
        Ok(Self {
            repo: format!("{owner}/{repo}"),
            number,
        })
    }
    pub fn lookup(&self, pin: [u8; 32], live: impl Fn() -> bool) -> Result<RemoteEvidence> {
        if !cfg!(debug_assertions) || !live() {
            return Err("disabled".into());
        }
        let exe = Path::new(GH);
        let cwd = exe.parent().ok_or("installation")?;
        let _dir = crate::scan::local_directory(cwd)?;
        let mut f = open(exe, false)?;
        if links(&f)? != 1 || f.metadata()?.len() > 128 * 1024 * 1024 {
            return Err("unavailable CLI".into());
        }
        let mut h = Sha256::new();
        std::io::copy(&mut f, &mut h)?;
        if h.finalize()[..] != pin {
            return Err("changed CLI".into());
        }
        let start = Instant::now();
        let active = || live() && start.elapsed() < Duration::from_secs(40);
        let get = |endpoint: &str, filter: &str| -> Result<String> {
            if !active() {
                return Err("cancelled".into());
            }
            let mut cmd = Command::new(exe);
            cmd.current_dir(cwd).env_clear().creation_flags(0x08000000);
            for k in [
                "SystemRoot",
                "USERPROFILE",
                "APPDATA",
                "LOCALAPPDATA",
                "TEMP",
                "TMP",
            ] {
                if let Some(v) = std::env::var_os(k) {
                    cmd.env(k, v);
                }
            }
            let mut child = cmd
                .env("GH_PROMPT_DISABLED", "1")
                .env("GH_NO_UPDATE_NOTIFIER", "1")
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .stdout(Stdio::piped())
                .args([
                    "api",
                    "--hostname",
                    "github.com",
                    "--method",
                    "GET",
                    endpoint,
                    "--jq",
                    filter,
                ])
                .spawn()?;
            let stdout = child.stdout.take().ok_or("output")?;
            let reader = std::thread::spawn(move || {
                let mut out = String::new();
                stdout.take(4097).read_to_string(&mut out)?;
                Ok::<_, io::Error>(out)
            });
            let success = loop {
                if !active() {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
                match child.try_wait() {
                    Ok(Some(s)) => break s.success(),
                    Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                    Err(_) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break false;
                    }
                }
            };
            let output = reader.join().map_err(|_| "output")??;
            if !success || !active() || output.len() > 4096 {
                return Err("unknown".into());
            }
            Ok(output.trim().to_owned())
        };
        self.check(get)
    }
    fn check(&self, get: impl Fn(&str, &str) -> Result<String>) -> Result<RemoteEvidence> {
        let prefix = format!("repos/{}", self.repo);
        let pr = format!("{prefix}/pulls/{}", self.number);
        let first = get(&pr, PR)?;
        type Fields = (
            u64,
            String,
            String,
            String,
            bool,
            Option<String>,
            String,
            bool,
        );
        let (id, repo, target, head, merged, merge, status, draft): Fields =
            serde_json::from_str(&first)?;
        if id != self.number
            || !repo.eq_ignore_ascii_case(&self.repo)
            || !valid_oid(&head)
            || target.len() > 220
            || !target.split('/').all(component)
        {
            return Err("mismatch".into());
        }
        let state = match (status.as_str(), merged, draft) {
            ("open", false, true) => "draft",
            ("open", false, false) => "open",
            ("closed", false, _) => "closed",
            ("closed", true, false) => "merged",
            _ => return Err("unknown state".into()),
        };
        let merge = merge.filter(|_| merged);
        let included = if merged {
            let sha = merge
                .as_deref()
                .filter(|s| valid_oid(s))
                .ok_or("missing merge")?;
            let reference = format!("{prefix}/git/ref/heads/{target}");
            let tip = get(&reference, ".object.sha")?;
            if !valid_oid(&tip) {
                return Err("unknown tip".into());
            }
            let status = get(
                &format!("{prefix}/compare/{sha}...{tip}?per_page=1"),
                ".status",
            )?;
            if get(&reference, ".object.sha")? != tip || get(&pr, PR)? != first {
                return Err("changed".into());
            }
            match status.as_str() {
                "identical" | "ahead" => Some(true),
                "behind" | "diverged" => Some(false),
                _ => None,
            }
        } else {
            None
        };
        Ok(RemoteEvidence {
            state,
            target,
            head,
            merge,
            included,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_bad_locator_and_changed_target() -> Result<()> {
        for tail in [
            "../x/pull/1",
            "x/y/pull/1?debug",
            "x/y/pull/01",
            "x/y/pull/0",
            "x/y/issues/1",
            "x/y/pull/1/",
        ] {
            assert!(PullRequest::parse(&format!("https://github.com/{tail}")).is_err());
        }
        let p = PullRequest::parse("https://github.com/example/sample/pull/1")?;
        let n = std::cell::Cell::new(0);
        let call = |url: &str, _: &str| -> Result<String> {
            if url.contains("/pulls/") {
                return Ok(serde_json::json!([
                    1,
                    "example/sample",
                    "main",
                    "1".repeat(40),
                    true,
                    "2".repeat(40),
                    "closed",
                    false
                ])
                .to_string());
            }
            if url.contains("/compare/") {
                return Ok("ahead".into());
            }
            n.set(n.get() + 1);
            Ok(if n.get() == 1 { "3" } else { "4" }.repeat(40))
        };
        assert!(p.check(call).is_err());
        assert_eq!(p.check(call)?.included, Some(true));
        Ok(())
    }
    #[test]
    #[ignore = "explicit read-only GitHub verification"]
    fn read_known_pulls() -> Result<()> {
        let pin = Sha256::digest(fs::read(GH)?).into();
        for n in [2, 3] {
            let p = PullRequest::parse(&format!("https://github.com/zxy920319/Witchup/pull/{n}"))?;
            assert!(p.lookup(pin, || false).is_err());
            let e = p.lookup(pin, || true)?;
            println!("PR {n} {} contained={:?}", e.state, e.included);
            if n == 2 {
                assert_eq!(e.included, Some(true))
            } else {
                assert_eq!(e.state, "draft");
                assert!(e.merge.is_none())
            }
        }
        Ok(())
    }
}
