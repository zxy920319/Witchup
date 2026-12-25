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
const PR: &str = "[.number,.base.repo.full_name,.base.ref,.head.sha,.merged,.merge_commit_sha,.state,.draft,.base.repo.id,.head.repo.id,.head.ref] | @json";

// A zero count is distinct from a successful run. A partial page or unknown
// state must never establish delivery. Only the server-reported head is used.
fn checks(
    prefix: &str,
    head: &str,
    get: &impl Fn(&str, &str) -> Result<String>,
) -> Result<Option<usize>> {
    let path = format!("{prefix}/commits/{head}");
    let runs = get(
        &format!("{path}/check-runs?filter=latest&per_page=100"),
        r#"[.total_count,(.check_runs | map(.head_sha) | unique),(.check_runs | map([.status,.conclusion]))] | @json"#,
    )?;
    type RunPage = (usize, Vec<String>, Vec<(String, Option<String>)>);
    let (total, heads, results): RunPage = serde_json::from_str(&runs)?;
    if total > 100
        || total != results.len()
        || (total == 0 && !heads.is_empty())
        || (total > 0 && heads != [head])
        || results.iter().any(|(status, c)| {
            status != "completed"
                || !matches!(c.as_deref(), Some("success" | "neutral" | "skipped"))
        })
    {
        return Ok(None);
    }
    let statuses = get(
        &format!("{path}/status?per_page=100"),
        r#"[.sha,.total_count,.state,(.statuses|map(.state))] | @json"#,
    )?;
    let (sha, n, state, entries): (String, usize, String, Vec<String>) =
        serde_json::from_str(&statuses)?;
    if sha != head
        || n > 100
        || n != entries.len()
        || entries.iter().any(|s| s != "success")
        || (n > 0 && state != "success")
        || (n == 0 && !matches!(state.as_str(), "pending" | "success"))
    {
        return Ok(None);
    }
    Ok(Some(n + total))
}

pub struct PullRequest {
    repo: String,
    number: u64,
}
#[derive(PartialEq, Eq)]
#[cfg_attr(test, derive(Clone))]
pub(crate) struct HubBinding {
    pub project: String,
    pub ticket: String,
    pub execution: String,
    pub snapshot: String,
    pub digest: String,
}
#[derive(serde::Serialize)]
pub struct RemoteEvidence {
    #[serde(skip)]
    pub(crate) binding: Option<HubBinding>,
    pub ticket: Option<String>,
    pub hub_ticket: Option<String>,
    #[serde(skip)]
    pub(crate) repo_id: u64,
    #[serde(skip)]
    pub(crate) source_id: u64,
    #[serde(skip)]
    pub(crate) source: String,
    pub state: &'static str,
    pub target: String,
    pub head: String,
    pub merge: Option<String>,
    pub included: Option<bool>,
    pub checks: Option<usize>,
}
impl RemoteEvidence {
    pub fn same_delivery(&self, other: &Self) -> bool {
        self.checks.is_some()
            && self.checks == other.checks
            && self.binding.is_some()
            && self.binding == other.binding
            && self.repo_id == other.repo_id
            && self.source_id == other.source_id
            && self.source == other.source
            && self.head == other.head
            && self.target == other.target
            && self.merge == other.merge
            && self.state == other.state
            && self.included == other.included
    }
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
    /// Typed receipts for the native publisher. Use only its independently
    /// verified commit and PR response, never the cleanup form's input.
    pub fn publication_proofs(&self, target: &str, head: &str) -> Result<([u8; 32], [u8; 32])> {
        if !valid_oid(head) || target.len() > 220 || !target.split('/').all(component) {
            return Err("invalid publication".into());
        }
        let repo = self.repo.to_ascii_lowercase();
        let commit = Sha256::digest(serde_json::to_vec(&("commit-v1", &repo, head))?).into();
        let pr = Sha256::digest(serde_json::to_vec(&(
            "pull-v1",
            &repo,
            self.number,
            target,
            head,
        ))?)
        .into();
        Ok((commit, pr))
    }
    fn associate(&self, dir: &Path, e: &mut RemoteEvidence) -> Result<()> {
        e.ticket = None;
        if e.checks.is_some()
            && e.state == "merged"
            && e.repo_id != 0
            && e.source_id == e.repo_id
            && e.included == Some(true)
            && e.merge.as_deref().is_some_and(valid_oid)
        {
            let (commit, pr) = self.publication_proofs(&e.target, &e.head)?;
            if let Some(t) =
                crate::coordinator::Ledger::open(dir)?.delivery_candidate(commit, pr)?
            {
                e.ticket = Some(crate::tools::proposal::uuid(t.ticket));
            }
        }
        Ok(())
    }
    pub fn delivery(
        &self,
        pin: [u8; 32],
        dir: &Path,
        live: impl Fn() -> bool,
    ) -> Result<RemoteEvidence> {
        let mut evidence = self.lookup(pin, &live)?;
        if !live() {
            return Err("cancelled".into());
        }
        self.associate(dir, &mut evidence)?;
        Ok(evidence)
    }
    /// A unique delivery is a locator only. Ask again before contacting
    /// GitHub and revalidate the trace during verification.
    pub fn discover(key: &str, live: impl Fn() -> bool) -> Result<String> {
        Self::current_pull(key, live)?.ok_or_else(|| "no current delivery".into())
    }
    /// None means Hub explicitly marked every recorded delivery historical.
    /// No historical locator may be used for a network query or checkout hold.
    pub fn current_pull(key: &str, live: impl Fn() -> bool) -> Result<Option<String>> {
        let (repo, trace) = crate::tools::proposal::evidence::trace(key, &live)?;
        if !live() {
            return Err("cancelled".into());
        }
        let rows = trace["Deliveries"].as_array().ok_or("no deliveries")?;
        if !rows.is_empty() && rows.iter().all(|d| d["Current"] == false) {
            return Ok(None);
        }
        let mut current = rows.iter().filter(|v| v["Current"] == true);
        let git = &current.next().ok_or("missing delivery")?["Git"];
        let [item] = git["Merges"].as_array().ok_or("missing pulls")?.as_slice() else {
            return Err("select one pull".into());
        };
        if !live()
            || current.next().is_some()
            || git["Repository"] != repo["id"]
            || git["BindingRevision"] != repo["revision"]
        {
            return Err("unbound repository".into());
        }
        let name = repo["name"].as_str().ok_or("missing repository")?;
        let number = item["pr"].as_u64().ok_or("missing number")?;
        let url = format!("https://github.com/{name}/pull/{number}");
        Self::parse(&url)?;
        Ok(Some(url))
    }
    pub fn hub_delivery(
        &self,
        pin: [u8; 32],
        key: &str,
        live: impl Fn() -> bool,
    ) -> Result<RemoteEvidence> {
        use crate::tools::proposal::evidence;
        let (repo, trace) = evidence::trace(key, &live)?;
        if !repo["name"]
            .as_str()
            .is_some_and(|v| v.eq_ignore_ascii_case(&self.repo))
        {
            return Err("wrong repository".into());
        }
        let mut remote = self.lookup(pin, &live)?;
        if live() && evidence::matches(&repo, &trace, self.number, &remote) {
            let (now, current) = evidence::trace(key, &live)?;
            if !live()
                || repo["id"] != now["id"]
                || repo["name"] != now["name"]
                || repo["revision"] != now["revision"]
                || trace["Ticket"] != current["Ticket"]
                || trace["Deliveries"] != current["Deliveries"]
                || !evidence::matches(&now, &current, self.number, &remote)
            {
                return Err("delivery changed".into());
            }
            let delivery = current["Deliveries"]
                .as_array()
                .and_then(|v| v.iter().find(|row| row["Current"] == true))
                .ok_or("missing delivery")?;
            remote.binding = Some(HubBinding {
                project: evidence::evidence_project(key)?.to_string(),
                ticket: current["Ticket"]
                    .as_str()
                    .ok_or("missing ticket")?
                    .to_owned(),
                execution: delivery["Execution"]
                    .as_str()
                    .ok_or("execution")?
                    .to_owned(),
                snapshot: delivery["Git"]["Snapshot"]
                    .as_str()
                    .ok_or("snapshot")?
                    .to_owned(),
                digest: delivery["Digest"].as_str().ok_or("digest")?.to_owned(),
            });
            remote.hub_ticket = Some(key.to_owned());
        }
        Ok(remote)
    }
    pub fn lookup(&self, pin: [u8; 32], live: impl Fn() -> bool) -> Result<RemoteEvidence> {
        Self::with_api(pin,&live,|get| self.check(get))
    }
    pub(crate) fn with_api<T>(pin:[u8;32],live:&dyn Fn()->bool,query:impl FnOnce(&dyn Fn(&str,&str)->Result<String>)->Result<T>)->Result<T>{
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
        query(&get)
    }
    pub(crate) fn check(&self, get: impl Fn(&str, &str) -> Result<String>) -> Result<RemoteEvidence> {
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
            u64,
            Option<u64>,
            String,
        );
        let (id, repo, target, head, merged, merge, status, draft,repo_id,source_id,source): Fields =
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
        let mut verified = None;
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
            verified = checks(&prefix, &head, &get)?;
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
            binding: None,
            hub_ticket: None,
            repo_id,
            source_id: source_id.unwrap_or_default(),
            source,
            ticket: None,
            state,
            target,
            head,
            merge,
            included,
            checks: verified,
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
        assert!(p.lookup([0; 32], || false).is_err());
        assert!(p.check(|_, _| Err("offline".into())).is_err());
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
                    false,
                    1,
                    1,
                    "feature"
                ])
                .to_string());
            }
            if url.contains("/check-runs?") {
                return Ok("[0,[],[]]".into());
            }
            if url.contains("/status?") {
                return Ok(serde_json::json!(["1".repeat(40), 0, "pending", []]).to_string());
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
    fn incomplete_or_failed_remote_checks_block_delivery() -> Result<()> {
        use serde_json::json;
        let head = "1".repeat(40);
        let empty = json!([head, 0, "pending", []]);
        let run = |r: serde_json::Value, s: serde_json::Value| {
            checks("repos/example/sample", &head, &|url, _| {
                assert!(url.contains(&head));
                Ok(if url.contains("/check-runs?") {
                    r.to_string()
                } else {
                    s.to_string()
                })
            })
        };
        let pass = json!([1, [head], [["completed", "success"]]]);
        assert_eq!(
            run(pass.clone(), json!([head, 1, "success", ["success"]]))?,
            Some(2)
        );
        for r in [
            json!([1, [head], [["completed", "failure"]]]),
            json!([1, [head], [["in_progress", null]]]),
            json!([2, [head], [["completed", "success"]]]),
            json!([1, ["2".repeat(40)], [["completed", "success"]]]),
        ] {
            assert_eq!(run(r, empty.clone())?, None);
        }
        for s in [
            json!([head, 1, "failure", ["failure"]]),
            json!([head, 1, "pending", ["pending"]]),
            json!([head, 2, "success", ["success"]]),
            json!(["2".repeat(40), 0, "pending", []]),
        ] {
            assert_eq!(run(pass.clone(), s)?, None);
        }
        Ok(())
    }
    #[test]
    fn receipt_requires_unique_execution() -> Result<()> {
        use crate::{
            coordinator::{Event, Ledger},
            delegation::{Capability, Grant, Offer, Request, Target},
        };
        let dir = tempfile::tempdir()?;
        let p = PullRequest::parse("https://github.com/example/sample/pull/1")?;
        let other = PullRequest::parse("https://github.com/example/sample/pull/2")?;
        let head = "1".repeat(40);
        let (commit, pr) = p.publication_proofs("main", &head)?;
        let mut e = RemoteEvidence {
            binding: None,
            hub_ticket: None,
            repo_id: 1,
            source_id: 1,
            source: "feature".into(),
            ticket: None,
            state: "merged",
            target: "main".into(),
            head: head.clone(),
            merge: Some("2".repeat(40)),
            included: Some(true),
            checks: Some(0),
        };
        let mut ledger = Ledger::open(dir.path())?;
        let db = crate::store::control(dir.path())?;
        for i in [1, 2] {
            let target = Target {
                workspace: [1; 16],
                project: [2; 16],
                device: [3; 16],
                operator: [4; 16],
                ticket: [i; 16],
                execution: [i; 16],
                snapshot: [7; 16],
                revision: 1,
            };
            let physical = crate::coordinator::Baseline {
                workspace: [i + 20; 32],
                branch: [4; 32],
                remote: [5; 32],
                head: [6; 32],
                file: [7; 32],
                contents: [8; 32],
            };
            let req = Request {
                grant: Grant {
                    offer: Offer {
                        version: 1,
                        target,
                        challenge: [8; 16],
                        capability: Capability::CodexFilterChange,
                    },
                    lease: [9; 16],
                    epoch: 1,
                    issued: 1,
                    expires: i64::MAX,
                },
                request: [i; 16],
                approval: [10; 16],
                worktree: [i; 32],
                baseline: physical.fingerprint(),
                input: [12; 32],
            };
            let k = req.intent()?;
            ledger.admit_bound(&k, true, || true, Some(&serde_json::to_vec(&req)?))?;
            // Exercise every production transition with synthetic evidence.
            let live = || true;
            let bound = crate::coordinator::Baseline {
                workspace: k.workspace,
                ..physical
            };
            let after = [42; 32];
            ledger.record(&k, Event::Approved, bound.fingerprint(), live)?;
            ledger.receipt(
                &k,
                wumode_file_worker::Launch { pid: 7, created: 9 },
                [3; 32],
                live,
            )?;
            ledger.record(&k, Event::Result, after, live)?;
            ledger.record(&k, Event::Exited, [4; 32], live)?;
            ledger.prepare_change(&k, bound, bound, after, live)?;
            for (seq, _) in ledger.pending(&k)? {
                ledger.acknowledge(&k, seq)?
            }
            ledger.register_checkout(&req, physical, after, live)?;
            ledger.record(&k, Event::Applied, after, live)?;
            let [(seq, _)] = ledger.pending(&k)?[..] else {
                panic!("change receipt missing")
            };
            ledger.acknowledge(&k, seq)?;
            ledger.release_checkout(&req, seq)?;
            for event in [
                Event::Diff,
                Event::Build,
                Event::Unit,
                Event::Integration,
                Event::Acceptance,
            ] {
                ledger.record(&k, event, [event as u8 + 1; 32], live)?;
            }
            ledger.record(&k, Event::Commit, commit, || true)?;
            ledger.record(&k, Event::PullRequest, pr, || true)?;
            p.associate(dir.path(), &mut e)?;
            assert_eq!(e.ticket.is_some(), i == 1);
            if i == 1 {
                for damage in [
                    "DELETE FROM turn_events WHERE kind='unit'",
                    "DELETE FROM turn_events WHERE kind='acceptance'",
                    "UPDATE turn_events SET proof=zeroblob(32) WHERE kind='unit'",
                    "UPDATE turn_events SET proof=zeroblob(32) WHERE kind='integration'",
                    "UPDATE turn_events SET proof=zeroblob(31) WHERE kind='build'",
                    "UPDATE turn_events SET ack=0 WHERE kind='exit_ok'",
                    "UPDATE turn_events SET proof=randomblob(32) WHERE kind='verified_change'",
                    "UPDATE checkout_assignments SET released=NULL",
                    "UPDATE checkout_assignments SET binding=randomblob(32)",
                    "UPDATE turns SET phase='complete'",
                    "UPDATE turns SET pid=NULL",
                ] {
                    let copy = tempfile::tempdir()?;
                    db.execute(
                        "VACUUM INTO ?",
                        [copy.path().join("wumode.db").to_str().unwrap()],
                    )?;
                    let changed = crate::store::control(copy.path())?;
                    assert_eq!(changed.execute(damage, [])?, 1);
                    assert!(p.associate(copy.path(), &mut e).is_err());
                    assert!(e.ticket.is_none());
                }
            }
            assert_eq!(ledger.existing(&k)?.as_deref(), Some("review"));
            for state in ["draft", "open", "closed"] {
                e.state = state;
                p.associate(dir.path(), &mut e)?;
                assert!(e.ticket.is_none());
            }
            e.state = "merged";
            for source in [0, 2] {
                e.source_id = source;
                p.associate(dir.path(), &mut e)?;
                assert!(e.ticket.is_none());
            }
            e.source_id = 1;
            e.merge = Some("invalid".into());
            p.associate(dir.path(), &mut e)?;
            assert!(e.ticket.is_none());
            e.merge = Some("2".repeat(40));
            other.associate(dir.path(), &mut e)?;
            assert!(e.ticket.is_none());
            e.included = Some(false);
            p.associate(dir.path(), &mut e)?;
            assert!(e.ticket.is_none());
            e.included = Some(true);
            e.target = "other".into();
            p.associate(dir.path(), &mut e)?;
            assert!(e.ticket.is_none());
            e.target = "main".into();
            e.head = "3".repeat(40);
            p.associate(dir.path(), &mut e)?;
            assert!(e.ticket.is_none());
            e.head = head.clone();
        }
        Ok(())
    }
    #[test]
    #[ignore = "explicit read-only Hub verification of a historical delivery"]
    fn historical_delivery_is_not_current() -> Result<()> {
        let key = crate::names::env_var("WUMODE_TEST_TICKET", "WITCHUP_TEST_TICKET")?;
        let (repo, trace) = crate::tools::proposal::evidence::trace(&key, || true)?;
        let rows = trace["Deliveries"].as_array().ok_or("missing history")?;
        assert!(!rows.is_empty() && rows.iter().all(|d| d["Current"] == false));
        assert!(rows.iter().any(|d| d["Git"]["Repository"] == repo["id"]
            && d["Git"]["Snapshot"] != trace["Steps"][0]["Snapshot"]));
        assert!(PullRequest::current_pull(&key, || true)?.is_none());
        assert!(PullRequest::discover(&key, || true).is_err());
        Ok(())
    }
    #[test]
    #[ignore = "explicit read-only Hub and GitHub verification"]
    fn read_known_delivery() -> Result<()> {
        let key = crate::names::env_var("WUMODE_TEST_TICKET", "WITCHUP_TEST_TICKET")?;
        let url = crate::names::env_var("WUMODE_TEST_PR", "WITCHUP_TEST_PR")?;
        assert!(PullRequest::discover(&key, || false).is_err());
        let resolved = PullRequest::discover(&key, || true)?;
        assert_eq!(resolved, url);
        let p = PullRequest::parse(&resolved)?;
        let pin = Sha256::digest(fs::read(GH)?).into();
        let e = p.hub_delivery(pin, &key, || true)?;
        assert_eq!(e.hub_ticket.as_deref(), Some(key.as_str()));
        let b = e.binding.as_ref().ok_or("missing binding")?;
        crate::tools::proposal::evidence::require_done(
            &b.ticket,
            (&b.ticket, &b.execution, &b.snapshot, &b.digest),
            &e.source,
            &e.target,
            &|| true,
        )?;
        let (repo, mut trace) = crate::tools::proposal::evidence::trace(&key, || true)?;
        for path in [
            "/Deliveries/0/Git/BindingRevision",
            "/Deliveries/0/Git/Repository",
            "/Deliveries/0/Git/Branch",
            "/Deliveries/0/Git/Target",
            "/Deliveries/0/Git/Merges/0/head",
            "/Deliveries/0/Git/Merges/0/result",
            "/Deliveries/0/Git/Snapshot",
            "/Deliveries/0/Execution",
            "/Deliveries/0/Digest",
        ] {
            let mut changed = trace.clone();
            *changed.pointer_mut(path).ok_or("missing field")? = serde_json::Value::Null;
            assert!(!crate::tools::proposal::evidence::matches(
                &repo, &changed, p.number, &e
            ));
        }
        let d = &mut trace["Deliveries"][0];
        d["Current"] = false.into();
        assert!(!crate::tools::proposal::evidence::matches(
            &repo, &trace, p.number, &e
        ));
        let draft = PullRequest::parse(&crate::names::env_var("WUMODE_TEST_DRAFT", "WITCHUP_TEST_DRAFT")?)?.hub_delivery(
            pin,
            &key,
            || true,
        )?;
        assert_eq!(draft.state, "draft");
        assert!(draft.hub_ticket.is_none());
        Ok(())
    }
    #[test]
    #[ignore = "explicit read-only GitHub verification"]
    fn read_known_pulls() -> Result<()> {
        let pin = Sha256::digest(fs::read(GH)?).into();
        for n in [2, 3] {
            let p = PullRequest::parse(&format!("https://github.com/zxy920319/WuMode-Deck/pull/{n}"))?;
            assert!(p.lookup(pin, || false).is_err());
            let dir = tempfile::tempdir()?;
            let e = p.delivery(pin, dir.path(), || true)?;
            assert!(e.ticket.is_none());
            println!(
                "PR {n} {} contained={:?} checks={:?}",
                e.state, e.included, e.checks
            );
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
