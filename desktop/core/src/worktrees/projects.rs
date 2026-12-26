//! Project views are evidence, never authority to remove a checkout.
//! One pass over workspace candidates, one group per physical common Git directory.
use super::*;
#[path = "project_policy.rs"]
pub mod policy;
#[path = "project_resources.rs"]
mod resources;
pub use resources::sample;

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn number(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}
fn path(v: &Value) -> PathBuf {
    norm(Path::new(text(v)))
}
fn matches_repo(project: &Value, row: &Value) -> bool {
    project["trees"].as_array().is_some_and(|trees| {
        trees
            .iter()
            .any(|t| t["verified"] == true && path(&t["path"]) == path(&row["repo"]))
    })
}

#[derive(Default)]
pub(super) struct Index {
    roots: BTreeSet<PathBuf>,
    entries: BTreeMap<PathBuf, (Option<PathBuf>, String)>,
    pub(super) partial: bool,
    pub(super) shared: BTreeMap<[u32; 3], u64>,
}
impl Index {
    pub(super) fn observe(
        &mut self,
        dir: &Path,
        parent: Option<&Path>,
        roots: &[PathBuf],
        has_git: bool,
    ) {
        if has_git {
            let main = rust_cache::primary(dir, roots);
            if let Some(ref root) = main {
                self.roots.insert(root.clone());
            }
            let why = if main.is_none() {
                "Git 元数据不可用"
            } else if main.as_deref() == Some(dir) {
                "主仓库"
            } else if rust_cache::registration(dir, roots).is_err() {
                "已迁移"
            } else {
                "关联检出"
            };
            self.entries.insert(dir.to_owned(), (main, why.into()));
        } else if dir.parent().is_some_and(|p| {
            matches!(
                name(p),
                "worktrees" | ".worktrees" | "worktree" | ".worktree"
            )
        }) {
            self.entries.insert(
                dir.to_owned(),
                (parent.map(Path::to_owned), "未登记辅助目录".into()),
            );
        }
    }

    pub(super) fn build(
        self,
        roots: &[PathBuf],
        panel: &Value,
        rows: &[Value],
        live: &impl Fn() -> bool,
    ) -> crate::Result<Vec<Value>> {
        let mut groups = Vec::new();
        let mut seen = BTreeSet::new();
        let stamp = now();
        let prior = panel["items"].as_array().ok_or("盘点不可读")?;
        for main in &self.roots {
            if !live() {
                return Err("已暂停".into());
            }
            let common = main.join(".git");
            let Ok(key_id) = key(&common) else { continue };
            let id = hash(&json!([norm(&common), key_id]));
            if !seen.insert(key_id) {
                continue;
            }
            let mut members = BTreeMap::<PathBuf, Value>::new();
            let list = git(main, &["worktree", "list", "--porcelain", "-z"]);
            for entry in list.as_deref().unwrap_or("").split("\0\0") {
                let Some(raw) = field(entry, "worktree ") else {
                    continue;
                };
                let p = Path::new(raw);
                let mut reason = if field(entry, "prunable").is_some() {
                    "失效登记"
                } else if field(entry, "locked").is_some() {
                    "已锁定"
                } else if field(entry, "detached").is_some() {
                    "游离 HEAD"
                } else {
                    "登记待核验"
                };
                if !roots.iter().any(|r| norm(p).starts_with(norm(r))) {
                    reason = "授权范围外，仅登记"
                }
                let branch = field(entry, "branch ")
                    .unwrap_or("")
                    .trim_start_matches("refs/heads/");
                members.insert(norm(p),json!({"path":raw,"branch":branch,"state":reason,"registered":true,"verified":false,"source":"Git 登记","aliases":[raw]}));
            }
            for (p, (owner, kind)) in &self.entries {
                if owner.as_ref() != Some(main) {
                    continue;
                }
                let member = members
                    .entry(norm(p))
                    .or_insert_with(|| json!({"path":display(p),"aliases":[],"state":kind}));
                member["path"] = json!(display(p));
                member["source"] = json!(kind);
                member["verified"] = json!(kind != "未登记辅助目录");
                member["identity"] = json!(key(p).ok());
                let aliases = member["aliases"].as_array_mut().unwrap();
                for root in roots {
                    if norm(p).starts_with(norm(root)) {
                        let label = json!(display(root));
                        if !aliases.contains(&label) {
                            aliases.push(label);
                        }
                    }
                }
                let reviewed = prior.iter().find(|r| {
                    r["kind"].is_null()
                        && path(&r["path"]) == norm(p)
                        && path(&r["repo"]) == norm(main)
                });
                if let Some(row) = reviewed {
                    for k in ["reason", "merge", "active", "modified", "branch", "target"] {
                        member[k] = row[k].clone();
                    }
                }
                if kind == "主仓库" || kind == "已迁移" {
                    member["state"] = json!(kind);
                } else if member["state"] == "登记待核验" || member["state"] == "关联检出"
                {
                    member["state"] = member["reason"]
                        .as_str()
                        .map(|s| json!(s))
                        .unwrap_or(json!("远端状态未知"));
                }
                if kind == "关联检出" && reviewed.is_none() {
                    if let Ok(changes) = git(
                        p,
                        &[
                            "status",
                            "--porcelain=v1",
                            "--untracked-files=normal",
                            "--ignore-submodules=all",
                        ],
                    ) {
                        member["localChanges"] = json!(!changes.is_empty());
                    }
                    if let Ok(target) = target(main)
                        && let Ok(head) = git(p, &["rev-parse", "HEAD"])
                    {
                        member["merge"] = json!(merge_fact(main, &json!({"head":head}), &target));
                    }
                }
                if member["active"] == true {
                    member["state"] = json!("在用")
                }
                if number(&member["modified"]) > 0 {
                    member["localChanges"] = json!(true);
                }
            }
            let mut group = json!({"id":id,"repo":display(main),"common":display(&common),"identity":key_id,
                "time":stamp,"partial":self.partial||list.is_err(),"trees":members.into_values().collect::<Vec<_>>()});
            totals(&mut group, rows);
            groups.push(group);
        }
        let unknown=self.entries.into_iter().filter(|(_, (owner,_))|owner.is_none()).map(|(p,(_,reason))|
            json!({"path":display(&p),"source":"本地目录","state":reason,"verified":false})).collect::<Vec<_>>();
        if !unknown.is_empty() {
            groups.push(json!({"id":"unknown","repo":"未归属目录","time":stamp,"partial":true,"trees":unknown}));
        }
        let shared = self.shared.values().sum::<u64>();
        for g in &mut groups {
            g["sharedTotal"] = json!(shared);
        }
        Ok(groups)
    }
}
fn totals(group: &mut Value, rows: &[Value]) {
    let mut types = BTreeMap::<String, u64>::new();
    let mut versions = BTreeSet::new();
    let mut origins = BTreeMap::<PathBuf, BTreeSet<String>>::new();
    let mut by_repo = BTreeMap::<PathBuf, u64>::new();
    let mut estimate = 0;
    for row in rows.iter().filter(|v| v["cache"] == true) {
        if !matches_repo(group, row) {
            continue;
        }
        let Some(n) = row["facts"]["singleBytes"].as_u64() else {
            group["partial"] = json!(true);
            continue;
        };
        *types.entry(text(&row["kind"]).to_owned()).or_default() += n;
        *by_repo.entry(path(&row["repo"])).or_default() += n;
        if row["eligible"] == true && row["held"] != true && row["protected"] != true {
            estimate += number(&row["facts"]["estimate"]);
        }
        if let Some(task) = row["origin"]["task"].as_str() {
            versions.insert(task.to_owned());
            origins
                .entry(path(&row["repo"]))
                .or_default()
                .insert(task.chars().take(12).collect());
        }
    }
    group["bytes"] = json!(types.values().sum::<u64>());
    group["types"] = json!(types);
    group["versions"] = json!(versions.len());
    group["estimate"] = json!(estimate);
    let mut count = 0;
    for tree in group["trees"].as_array_mut().unwrap() {
        if tree["verified"] == true {
            tree["task"] = json!(
                origins.get(&path(&tree["path"])).map(|set| set
                    .iter()
                    .take(8)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、"))
            );
            tree["bytes"] = json!(by_repo.get(&path(&tree["path"])).copied().unwrap_or(0));
            if tree["source"] != "主仓库" {
                count += 1;
            }
        }
    }
    group["count"] = json!(count);
}

fn growth(current: &Value, days: u64, history: &[Value]) -> Value {
    let today = number(&current["time"]) / DAY;
    if current["partial"] == true || today < days {
        return Value::Null;
    }
    let mut base = None;
    for i in 1..=days {
        let Some(v) = history.iter().find(|v| {
            number(&v["time"]) / DAY == today - i
                && v["scope"] == current["scope"]
                && v["partial"] == false
        }) else {
            return Value::Null;
        };
        base = Some(v);
    }
    let Some(base) = base else { return Value::Null };
    let mut changes = BTreeMap::new();
    for v in [base, current] {
        if let Some(types) = v["types"].as_object() {
            for k in types.keys() {
                changes.insert(
                    k,
                    number(&current["types"][k]) as i64 - number(&base["types"][k]) as i64,
                );
            }
        }
    }
    json!({"from":base["time"],"delta":number(&current["bytes"]) as i64-number(&base["bytes"]) as i64,"types":changes})
}

// Reuse committed disk scans when available. Logical bytes are a separate
// measurement from the unique allocation of cache files. Nested checkouts
// are subtracted before summing, so a repository never covers its children.
fn indexed_path(summary: &crate::store::Summary, p: &Path) -> Option<String> {
    for range in &summary.ranges {
        let (prefix, raw) = range.split_once(" · ").unwrap_or(("", range));
        let root = Path::new(raw);
        let Ok(rel) = p.strip_prefix(root) else {
            continue;
        };
        let mut path = PathBuf::from(prefix);
        path.push(rel);
        return Some(path.to_str()?.to_owned());
    }
    None
}
fn rollup(
    tx: &rusqlite::Transaction<'_>,
    id: i64,
    prefix: &str,
) -> crate::Result<BTreeMap<String, u64>> {
    let mut query = tx.prepare_cached(
        "SELECT coalesce(category,'other'),sum(bytes) FROM entries
       WHERE run=?1 AND path>=?2 AND path<?3 GROUP BY category",
    )?;
    let start = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}\\")
    };
    let rows = query.query_map(
        rusqlite::params![
            id,
            start,
            if prefix.is_empty() {
                "\u{10ffff}".to_owned()
            } else {
                format!("{prefix}]")
            }
        ],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub(super) fn enrich(
    state: &Path,
    groups: &mut [Value],
    live: &impl Fn() -> bool,
) -> crate::Result<()> {
    if !state.join("inventory.db").is_file() {
        return Ok(());
    }
    let Ok(scans) = crate::store::history(state) else {
        return Ok(());
    };
    let paths = groups
        .iter()
        .flat_map(|g| g["trees"].as_array().unwrap())
        .filter(|t| t["verified"] == true)
        .map(|t| PathBuf::from(text(&t["path"])))
        .collect::<BTreeSet<_>>();
    let mut covered = BTreeSet::new();
    for scan in scans
        .iter()
        .filter(|s| s.available && s.status == "complete")
    {
        let targets = paths
            .iter()
            .filter(|p| !covered.contains(*p))
            .filter_map(|p| indexed_path(scan, p).map(|key| (p, key)))
            .collect::<Vec<_>>();
        if targets.is_empty() {
            continue;
        }
        let result = crate::store::snapshot(state, scan.id, true, |tx| {
            let mut out = BTreeMap::new();
            for (p, key) in &targets {
                if !live() {
                    return Err("已暂停".into());
                }
                let mut types = rollup(tx, scan.id, key)?;
                if types.is_empty() {
                    continue;
                }
                for child in paths
                    .iter()
                    .filter(|sub| sub.starts_with(p) && sub.as_path() != p.as_path())
                {
                    if child.ancestors().skip(1).find(|a| paths.contains(*a)) != Some(p.as_path()) {
                        continue;
                    }
                    if let Some(subkey) = indexed_path(scan, child) {
                        for (k, v) in rollup(tx, scan.id, &subkey)? {
                            let n = types.entry(k).or_default();
                            *n = n.saturating_sub(v);
                        }
                    }
                }
                out.insert((*p).clone(), types);
            }
            Ok(out)
        });
        if !live() {
            return Err("已暂停".into());
        }
        let Ok(entries) = result else { continue };
        for g in groups.iter_mut() {
            for t in g["trees"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .filter(|v| v["verified"] == true)
            {
                let p = PathBuf::from(text(&t["path"]));
                if let Some(types) = entries.get(&p) {
                    t["disk"] = json!({"time":scan.started,"logical":types.values().sum::<u64>(),"types":types});
                    covered.insert(p);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn commit(
    tx: &rusqlite::Connection,
    groups: Vec<Value>,
    roots: &[PathBuf],
) -> crate::Result<()> {
    let scope = hash(&json!(
        roots.iter().map(|r| norm(r)).collect::<BTreeSet<_>>()
    ));
    tx.execute("DELETE FROM tree_review WHERE k LIKE 'index:%'", [])?;
    for mut g in groups {
        let id = text(&g["id"]).to_owned();
        g["scope"] = json!(scope);
        let trees = g["trees"].take();
        let prefix = format!("daily:{id}:");
        let day = number(&g["time"]) / DAY;
        let history = load(tx, &prefix)?;
        tx.execute(
            "DELETE FROM tree_review WHERE k LIKE ? AND CAST(substr(k,?) AS INTEGER)<?",
            rusqlite::params![
                format!("{prefix}%"),
                prefix.len() + 1,
                day.saturating_sub(8)
            ],
        )?;
        save(tx, &format!("{prefix}{day}"), &g)?;
        g["day"] = growth(&g, 1, &history);
        g["week"] = growth(&g, 7, &history);
        save(tx, &format!("index:group:{id}"), &g)?;
        for (i, chunk) in trees.as_array().unwrap().chunks(12).enumerate() {
            save(tx, &format!("index:tree:{id}:{i}"), &json!(chunk))?;
        }
    }
    Ok(())
}

pub fn list(state: &Path) -> crate::Result<Vec<Value>> {
    let c = db(state)?;
    let tx = c.unchecked_transaction()?;
    let mut list = load(&tx, "index:group:")?
        .into_iter()
        .filter(Value::is_object)
        .collect::<Vec<_>>();
    for g in &mut list {
        let id = text(&g["id"]).to_owned();
        let mut rows = Vec::new();
        for row in load(&tx, &format!("index:tree:{id}:"))?.into_iter().rev() {
            rows.extend(row.as_array().ok_or("项目索引异常")?.clone())
        }
        g["trees"] = json!(rows);
        g["policy"] = load(&tx, &format!("limits:{id}"))?
            .into_iter()
            .next()
            .unwrap_or_default();
    }
    list.sort_by_key(|g| std::cmp::Reverse(number(&g["bytes"])));
    Ok(list)
}

#[test]
fn project_history_requires_continuous_coverage() {
    let point = |i: u64| json!({"time":DAY*i,"bytes":i*30,"types":{"npm":10*i,"Rust":20*i},"partial":false,"scope":"test"});
    let mut days = (1..8).map(point).collect::<Vec<_>>();
    assert_eq!(growth(&point(8), 1, &days)["delta"], 30);
    assert_eq!(growth(&point(8), 7, &days)["types"]["Rust"], 140);
    days[3]["partial"] = json!(true);
    assert!(growth(&point(8), 7, &days).is_null());
    days[6]["scope"] = json!("changed");
    assert!(growth(&point(8), 1, &days).is_null());
    assert!(growth(&point(8), 1, &[]).is_null());
}

#[test]
fn separate_drive_prefixes_keep_the_same_project_names_distinct() -> crate::Result<()> {
    let scan = crate::store::Summary {
        ranges: vec![r"C盘-1 · C:\".into(), r"D盘-2 · D:\".into()],
        ..Default::default()
    };
    let c = indexed_path(&scan, Path::new(r"C:\project")).unwrap();
    let d = indexed_path(&scan, Path::new(r"D:\project")).unwrap();
    assert_ne!(c, d);
    let mut db = rusqlite::Connection::open_in_memory()?;
    let tx = db.transaction()?;
    tx.execute_batch("CREATE TABLE entries(run INTEGER,path TEXT,bytes INTEGER,category TEXT);")?;
    for (name, n) in [(&c, 1), (&d, 2)] {
        tx.execute(
            "INSERT INTO entries VALUES(1,?,?,'build')",
            rusqlite::params![format!(r"{name}\fixture"), n],
        )?;
    }
    assert_eq!(rollup(&tx, 1, &c)?["build"], 1);
    assert_eq!(rollup(&tx, 1, &d)?["build"], 2);
    Ok(())
}
