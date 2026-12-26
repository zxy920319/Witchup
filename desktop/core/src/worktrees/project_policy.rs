//! Project thresholds only notify. Completed-output retention is a separate,
//! explicit grant, bound to the common directory and task ledger.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub capacity: u64,
    pub growth: u64,
    pub trees: u32,
    pub versions: u32,
    pub snooze: u64,
    pub hours: u64,
    pub keep: u32,
    pub types: Vec<String>,
    pub automatic: bool,
}
impl Settings {
    fn valid(&self) -> bool {
        matches!(self.hours, 24 | 72 | 168)
            && self.keep <= 10000
            && (!self.automatic || !self.types.is_empty())
            && self
                .types
                .iter()
                .all(|v| matches!(v.as_str(), RUST | GO | PYTHON))
    }
    fn exceeded(&self, g: &Value) -> Vec<&'static str> {
        let mut flags = vec![];
        if self.capacity > 0 && number(&g["bytes"]) > self.capacity {
            flags.push("缓存容量")
        }
        if self.growth > 0 && number(&g["day"]["delta"]) > self.growth {
            flags.push("日增长")
        }
        if self.trees > 0 && number(&g["count"]) > self.trees.into() {
            flags.push("工作树数量")
        }
        if self.versions > 0 && number(&g["versions"]) > self.versions.into() {
            flags.push("输出版本数")
        }
        flags
    }
}
pub fn configure(
    state: &Path,
    id: &str,
    limits: Option<Settings>,
    confirm: impl FnOnce(&str) -> bool,
) -> crate::Result<()> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("项目编号无效".into());
    }
    let k = format!("limits:{id}");
    let c = db(state)?;
    let policy = if let Some(mut l) = limits {
        if !l.valid() {
            return Err("请核对期限和缓存类型".into());
        }
        let g = list(state)?
            .into_iter()
            .find(|g| g["id"] == id)
            .ok_or("请重新扫描")?;
        if l.snooze > 0 {
            l.snooze = now() + l.snooze.min(30 * DAY)
        }
        if l.automatic {
            if !verified(&g) {
                return Err("项目身份变化，请重新扫描".into());
            }
            if !confirm(&format!(
                "仅清理 {} 已完工的 Deck 受托输出。类型为 {}，完工并闲置满 {} 小时，每种保留最新 {} 个任务版本。巡检时永久删除，无法撤销。",
                text(&g["repo"]),
                l.types.join("、"),
                l.hours,
                l.keep
            )) {
                return Err("已取消".into());
            }
        }
        Some(json!(l))
    } else {
        None
    };
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let tx = c.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM tree_review WHERE k IN (?,?)",
        rusqlite::params![k, format!("threshold:{id}")],
    )?;
    if let Some(v) = policy {
        save(&tx, &k, &v)?
    }
    tx.commit()?;
    GENERATION.fetch_add(1, Ordering::SeqCst);
    Ok(())
}
fn verified(g: &Value) -> bool {
    let p = Path::new(text(&g["common"]));
    g["id"] != "unknown"
        && checked_dir(p).is_ok_and(|d| key(&d).is_ok_and(|k| json!(k) == g["identity"]))
}
fn due(l: &Settings, g: &Value, rows: &[Value], at: u64) -> Vec<Value> {
    let mut selected = vec![];
    for kind in l.types.iter().collect::<BTreeSet<_>>() {
        let all = rows
            .iter()
            .filter(|v| {
                v["kind"] == **kind
                    && v["cache"] == true
                    && v["moved"] == false
                    && v["origin"]["task"].is_string()
                    && matches_repo(g, v)
            })
            .collect::<Vec<_>>();
        let mut tasks = all
            .iter()
            .map(|v| (number(&v["origin"]["ended"]), text(&v["origin"]["task"])))
            .collect::<BTreeSet<_>>();
        let keep = (0..l.keep)
            .filter_map(|_| tasks.pop_last())
            .collect::<BTreeSet<_>>();
        for row in all {
            let end = number(&row["origin"]["ended"]);
            if end > 0
                && row["eligible"] == true
                && row["protected"] != true
                && row["held"] != true
                && number(&row["facts"]["ageHours"]) >= l.hours
                && at.saturating_sub(end) >= l.hours * 3600
                && !keep.contains(&(end, text(&row["origin"]["task"])))
            {
                selected.push(row.clone());
            }
        }
    }
    selected
}

fn notice(
    c: &rusqlite::Connection,
    g: &Value,
    l: &Settings,
    existing: &[String],
) -> crate::Result<Option<String>> {
    let id = text(&g["id"]);
    let k = format!("threshold:{id}");
    let flags = l.exceeded(g);
    if flags.is_empty() {
        c.execute("DELETE FROM tree_review WHERE k=?", [k])?;
        return Ok(None);
    }
    if now() < l.snooze || load(c, &k)?.first() == Some(&json!(flags)) {
        return Ok(None);
    }
    save(c, &k, &json!(flags))?;
    if existing.iter().any(|s| {
        s.strip_prefix("缓存预算提醒 · ").is_some_and(|p| {
            g["trees"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| path(&t["path"]) == norm(Path::new(p)))
        })
    }) {
        return Ok(None);
    }
    Ok(Some(format!(
        "缓存预算提醒 · {} · {}",
        text(&g["repo"]),
        flags.join("、")
    )))
}

pub fn patrol(
    state: &Path,
    roots: &[PathBuf],
    live: &impl Fn() -> bool,
    existing: &[String],
) -> crate::Result<Vec<String>> {
    journal::batch(|| {
        let generation = GENERATION.load(Ordering::SeqCst);
        let active = || generation == GENERATION.load(Ordering::SeqCst) && live();
        let data = panel(state)?;
        let rows = data["items"].as_array().ok_or("缺少快照")?;
        let c = db(state)?;
        let mut notes = vec![];
        for g in list(state)? {
            let Ok(l) = serde_json::from_value::<Settings>(g["policy"].clone()) else {
                continue;
            };
            let main = path(&g["repo"]);
            if !active()
                || !l.valid()
                || !roots.iter().any(|r| main.starts_with(norm(r)))
                || !verified(&g)
            {
                continue;
            }
            if let Some(msg) = notice(&c, &g, &l, existing)? {
                notes.push(msg)
            }
            if !l.automatic
                || g["partial"] != false
                || now().saturating_sub(number(&g["time"])) > 3600
            {
                continue;
            }
            for row in due(&l, &g, rows, now()) {
                if !active() {
                    break;
                }
                let name = text(&row["path"]);
                let dir = norm(Path::new(name));
                let attempt = || -> crate::Result<()> {
                    let repo = path(&row["repo"]);
                    let scope = roots
                        .iter()
                        .filter(|r| repo.starts_with(norm(r)) && main.starts_with(norm(r)))
                        .min_by_key(|r| r.components().count())
                        .ok_or("工作树与主仓库没有共同授权根")?;
                    if roots.iter().any(|r| norm(r).starts_with(&dir))
                        || !verified(&g)
                        || rust_cache::primary(&repo, roots).is_none_or(|p| norm(&p) != main)
                    {
                        return Err("范围或 Git 登记变化".into());
                    }
                    let pins = crate::scan::local_directory(Path::new(name))?;
                    let ledger = crate::coordinator::Ledger::open(state)?;
                    let (task, lease, end) = ledger
                        .cache_origin(
                            &pins,
                            row["facts"]["written"].as_i64().ok_or("输出时间未知")?,
                        )?
                        .ok_or("缺少任务登记")?;
                    let root = crate::scan::local_directory(&repo)?;
                    let checkout =
                        crate::review::checkout_identity(root.last().ok_or("根目录身份未知")?)?;
                    let first = row["facts"]["firstWrite"]
                        .as_i64()
                        .ok_or("输出起始时间未知")?;
                    if row["origin"]["task"] != task
                        || row["origin"]["lease"] != lease
                        || row["origin"]["ended"] != end
                        || row["origin"]["output"] != row["key"]
                    {
                        return Err("任务或输出身份已变化".into());
                    }
                    let completed=c.query_row("SELECT EXISTS(SELECT 1 FROM turns t JOIN checkout_assignments a USING(execution)
                          WHERE lower(hex(t.execution))=? AND t.phase IN ('complete','applied') AND a.released IS NOT NULL AND t.lease=? AND a.root=? AND a.registered<=?
                          AND EXISTS(SELECT 1 FROM turn_events e WHERE e.execution=t.execution AND e.kind='verified_change' AND ack=1)
                          AND NOT EXISTS(SELECT 1 FROM turn_events e WHERE e.execution=t.execution AND ack=0))",rusqlite::params![task,lease,checkout,first],|r|r.get::<_,bool>(0))?;
                    if !completed {
                        return Err("未核实完工交付".into());
                    }
                    selected_scoped(state, &row, scope, &active)
                };
                match attempt() {
                    Ok(()) => notes.push(format!("{name} · 已移除，完工输出")),
                    Err(e) => {
                        skipped(state, name, &e.to_string())?;
                        notes.push(format!("{name} · 已跳过 · {e}"))
                    }
                }
            }
        }
        Ok(notes)
    })
}

#[test]
fn versions_are_per_task_and_never_grant_external_cleanup() {
    let p = json!({"trees":[{"verified":true,"path":"a"}]});
    let row = |id: u64| json!({"repo":"a","cache":true,"kind":RUST,"eligible":true,"moved":false,"origin":{"task":id.to_string(),"ended":id},"facts":{"ageHours":72}});
    let l = Settings {
        types: vec![RUST.into()],
        hours: 72,
        keep: 1,
        automatic: true,
        ..Default::default()
    };
    let mut external = row(1);
    external["origin"] = Value::Null;
    let mut protected = row(1);
    protected["protected"] = json!(true);
    let rows = [external, protected, row(2), row(3), row(3)];
    assert!(due(&l, &p, &rows, DAY).is_empty());
    assert_eq!(due(&l, &p, &rows, 4 * DAY), vec![row(2)]);
}

#[test]
fn released_output_requires_proof_and_reconciles_after_restart() -> crate::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir()?;
    let repo = tmp.path().join("repo");
    let state = tmp.path().join("state");
    let py = repo.join("__pycache__");
    fs::create_dir_all(&py)?;
    fs::create_dir(&state)?;
    for args in [
        vec!["init", "-b", "main"],
        vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "base",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .current_dir(&repo)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "NUL")
                .args(args)
                .output()?
                .status
                .success()
        );
    }
    let file = py.join("module.cpython-312.pyc");
    fs::write(repo.join("module.py"), "pass")?;
    fs::write(&file, [0u8; 8192])?;
    let written = now() - DAY * 4;
    for p in [&file, &py] {
        File::options()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(p)?
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(written))?;
    }
    let pins = crate::scan::local_directory(&repo)?;
    let root = crate::review::checkout_identity(pins.last().unwrap())?;
    let _ledger = crate::coordinator::Ledger::open(&state)?;
    let c = db(&state)?;
    c.execute_batch("INSERT INTO turns VALUES(x'01',x'01',zeroblob(16),x'01',x'01',x'01',12,1,'complete',NULL,NULL)")?;
    c.execute(
        "INSERT INTO checkout_assignments VALUES(zeroblob(16),?,x'01',x'02',?,NULL)",
        rusqlite::params![root, written - 30],
    )?;
    let roots = std::slice::from_ref(&repo);
    let scan = || super::super::scan(&state, roots, false, || true);
    scan()?;
    let id = list(&state)?[0]["id"].as_str().unwrap().to_owned();
    configure(
        &state,
        &id,
        Some(Settings {
            types: vec![PYTHON.into()],
            automatic: true,
            hours: 24,
            ..Default::default()
        }),
        |_| true,
    )?;
    let tick = || patrol(&state, roots, &|| true, &[]);
    tick()?;
    assert!(file.exists());
    c.execute("UPDATE checkout_assignments SET released=?", [written + 30])?;
    scan()?;
    tick()?;
    assert!(file.exists());
    c.execute_batch(
        "INSERT INTO turn_events(execution,kind,ack) VALUES(zeroblob(16),'verified_change',1)",
    )?;
    drop(c);
    drop(_ledger);
    scan()?;
    let report = tick()?;
    assert!(!file.exists(), "{report:?}");
    assert!(repo.join("module.py").exists());
    scan()?;
    assert!(tick()?.is_empty());
    assert_eq!(history(&state)?.len(), 1);
    assert!(history(&state)?[0]["freed"].is_i64());
    Ok(())
}

#[test]
fn thresholds_snooze_deduplicate_and_rearm_without_touching_pending_notices() -> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let c = db(tmp.path())?;
    save(&c, "notice", &json!(["pending"]))?;
    let mut l = Settings {
        capacity: 10,
        growth: 5,
        trees: 1,
        versions: 2,
        snooze: now() + DAY,
        ..Default::default()
    };
    let g = json!({"id":"fixture","repo":"a","trees":[{"path":"a"}],"bytes":11,"day":{"delta":6},"count":2,"versions":3});
    assert_eq!(l.exceeded(&g).len(), 4);
    assert!(notice(&c, &g, &l, &[])?.is_none());
    l.snooze = 0;
    assert!(notice(&c, &g, &l, &[])?.is_some());
    assert!(notice(&c, &g, &l, &[])?.is_none());
    assert_eq!(load(&c, "notice")?, vec![json!(["pending"])]);
    assert!(notice(&c, &g, &Settings::default(), &[])?.is_none());
    assert!(notice(&c, &g, &l, &["缓存预算提醒 · a".into()])?.is_none());
    assert!(notice(&c, &g, &l, &[])?.is_none());
    assert!(notice(&c, &json!({"id":"fixture"}), &l, &[])?.is_none());
    assert!(notice(&c, &g, &l, &[])?.is_some());
    Ok(())
}
