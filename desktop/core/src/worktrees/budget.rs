//! Project-specific opt-in. The older workspace recycle switch cannot
//! authorize these plans. Decisions always use a fresh local inventory.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
static REVISION: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub hours: u64,
    pub cap: u64,
    pub reserve: u64,
    pub automatic: bool,
}
fn id(row: &Value) -> String {
    hash(&json!([row["repo"], row["repoKey"]]))
}
fn valid(l: &Limits) -> bool {
    matches!(l.hours, 24 | 72 | 168)
        && (l.cap > 0 || l.reserve > 0)
        && l.cap <= 1 << 60
        && l.reserve <= 1 << 60
}
pub fn configure(
    state: &Path,
    project: &str,
    limits: Option<Limits>,
    confirm: impl FnOnce(&str) -> bool,
) -> crate::Result<()> {
    if project.len() != 64 || !project.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("请选择项目".into());
    }
    let k = format!("budget{project}");
    let c = db(state)?;
    if let Some(l) = limits {
        if !valid(&l) {
            return Err("请设置时间和至少一个空间阈值".into());
        }
        let data = panel(state)?;
        let item = data["items"]
            .as_array()
            .ok_or("请重新扫描")?
            .iter()
            .find(|r| r["cache"] == true && r["repoKey"].is_array() && id(r) == project)
            .ok_or("请重新扫描项目")?;
        let path = item["repo"].as_str().ok_or("项目失效")?;
        if json!(key(Path::new(path))?) != item["repoKey"] {
            return Err("项目已变化".into());
        }
        if l.automatic
            && !confirm(&format!(
                "每小时巡检 {path}\n缓存超过 {} GiB 或磁盘可用低于 {} GiB 时（0 表示关闭该条件），永久清理闲置满 {} 小时的 Rust、Go 缓存和 Python 字节码。npm 依赖和迁移目录仍需手动选择。",
                l.cap as f64 / 1073741824.,
                l.reserve as f64 / 1073741824.,
                l.hours
            ))
        {
            return Err("已取消".into());
        }
        REVISION.fetch_add(1, Ordering::SeqCst);
        save(&c, &k, &json!({"id":project,"repo":path,"limits":l}))?;
    } else {
        REVISION.fetch_add(1, Ordering::SeqCst);
        c.execute("DELETE FROM tree_review WHERE k=?", [k])?;
    }
    c.execute("DELETE FROM tree_review WHERE k=?",[format!("notified:{project}")])?;
    REVISION.fetch_add(1, Ordering::SeqCst);
    Ok(())
}
pub(super) fn pressure(l: &Limits, bytes: u64, repo: &Path) -> bool {
    (l.cap != 0 && bytes > l.cap)
        || (l.reserve != 0 && available(repo).is_some_and(|v| v >= 0 && (v as u64) < l.reserve))
}
fn eligible(row: &Value, hours: u64) -> bool {
    row["eligible"] == true
        && row["moved"] == false
        && row["cache"] == true
        && matches!(row["kind"].as_str(), Some(RUST | GO | PYTHON))
        && row["facts"]["ageHours"]
            .as_u64()
            .is_some_and(|n| n >= hours)
}
pub fn summary(state: &Path, panel: &Value) -> crate::Result<Vec<Value>> {
    let mut groups = BTreeMap::new();
    for policy in load(&db(state)?, "budget")? {
        let key = policy["id"].as_str().ok_or("预算失效")?.to_owned();
        groups.insert(key, policy);
    }
    let items = panel["items"].as_array().ok_or("扫描结果不可读")?;
    for row in items
        .iter()
        .filter(|v| v["cache"] == true && v["repoKey"].is_array())
    {
        let key = id(row);
        groups
            .entry(key.clone())
            .or_insert_with(|| json!({"id":key,"repo":row["repo"]}));
    }
    let mut totals = BTreeMap::<String, [u64; 4]>::new();
    for row in items.iter().filter(|v| v["cache"] == true) {
        let t = totals.entry(id(row)).or_default();
        t[0] += row["facts"]["singleBytes"].as_u64().unwrap_or_default();
        for (i, h) in [24, 72, 168].into_iter().enumerate() {
            if eligible(row, h) {
                t[i + 1] += row["facts"]["estimate"].as_u64().unwrap_or_default();
            }
        }
    }
    for (key, g) in &mut groups {
        let t = totals.get(key).copied().unwrap_or_default();
        g["bytes"] = json!(t[0]);
        g["trial"] = json!([t[1], t[2], t[3]]);
        g["present"] = json!(totals.contains_key(key));
        if totals.contains_key(key) {
            let repo = Path::new(g["repo"].as_str().ok_or("目录失效")?);
            let free = available(repo);
            let alert = serde_json::from_value::<Limits>(g["limits"].clone())
                .is_ok_and(|l| valid(&l) && pressure(&l, t[0], repo));
            g["alert"] = json!(alert);
            g["free"] = json!(free);
        }
    }
    Ok(groups.into_values().collect())
}

pub fn patrol(
    state: &Path,
    roots: &[PathBuf],
    live: &impl Fn() -> bool,
) -> crate::Result<Vec<String>> {
    journal::batch(|| patrol_inner(state, roots, live))
}
fn patrol_inner(
    state: &Path,
    roots: &[PathBuf],
    live: &impl Fn() -> bool,
) -> crate::Result<Vec<String>> {
    let revision = REVISION.load(Ordering::SeqCst);
    let active = || revision == REVISION.load(Ordering::SeqCst) && live();
    let data = panel(state)?;
    let mut notes = appdata::tool_alerts(state,&active)
        .unwrap_or_else(|e| vec![format!("工具缓存预算检查失败 · {e}")]);
    let c=db(state)?;
    for g in summary(state, &data)? {
        if !active(){break}
        let marker=format!("notified:{}",g["id"].as_str().ok_or("预算编号缺失")?);
        if g["alert"] != true {
            c.execute("DELETE FROM tree_review WHERE k=?",[marker])?;
            continue;
        }
        let l: Limits = serde_json::from_value(g["limits"].clone())?;
        let repo = Path::new(g["repo"].as_str().ok_or("目录失效")?);
        let Some(scope) = roots
            .iter()
            .filter(|r| norm(repo).starts_with(norm(r)))
            .min_by_key(|r| r.components().count())
        else {
            continue;
        };
        if load(&c,&marker)?.first()!=Some(&g["limits"]){
            notes.push(format!("缓存预算提醒 · {}", display(repo)));
            save(&c,&marker,&g["limits"])?;
        }
        if !l.automatic {
            continue;
        }
        let mut bytes = g["bytes"].as_u64().ok_or("统计未完成")?;
        let mut rows: Vec<_> = data["items"]
            .as_array()
            .ok_or("请重新扫描")?
            .iter()
            .filter(|v| eligible(v, l.hours) && g["id"] == id(v))
            .collect();
        rows.sort_by_key(|v| v["facts"]["written"].as_i64());
        for row in rows {
            if !active() || !pressure(&l, bytes, repo) {
                break;
            }
            let path = row["path"].as_str().ok_or("目录失效")?;
            if roots
                .iter()
                .any(|r| norm(r).starts_with(norm(Path::new(path))))
            {
                continue;
            }
            match selected_scoped(state, row, scope, &active) {
                Ok(()) => {
                    bytes =
                        bytes.saturating_sub(row["facts"]["estimate"].as_u64().unwrap_or_default());
                    notes.push(format!("{path} · 已移除，开发缓存"))
                }
                Err(e) => {
                    skipped(state, path, &e.to_string())?;
                    notes.push(format!("{path} · 已跳过 · {e}"));
                }
            }
        }
    }
    Ok(notes)
}
