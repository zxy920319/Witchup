//! Only tool-owned cache layouts. Never descend into installs or package stores.
use super::*;

const MIB: u64 = 1 << 20;
pub(super) const TOOLS: [(&str, &str, u64); 5] = [
    ("Go", "go-build", 2048),
    ("npm", "npm-cache/_cacache", 1024),
    ("pnpm", "pnpm-cache", 512),
    ("Node", "Temp/node-compile-cache", 256),
    ("pip", "pip/cache", 256),
];

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    pub cap: u64,
    pub hours: u64,
}
impl Policy {
    fn valid(self) -> bool {
        matches!(self.hours, 24 | 72 | 168) && (1..=1048576).contains(&self.cap)
    }
}
pub(super) fn policy(state: &Path, idx: usize) -> crate::Result<Policy> {
    let c = db(state)?;
    let v = load(&c, &format!("globalTool:{}", TOOLS[idx].0))?;
    let Some(value) = v.first() else {
        return Ok(Policy {
            cap: TOOLS[idx].2,
            hours: 24,
        });
    };
    let p: Policy = serde_json::from_value(value.clone())?;
    if !p.valid() {
        return Err("工具预算无效".into());
    }
    Ok(p)
}
pub(super) fn configure(state: &Path, values: &[String]) -> crate::Result<()> {
    let [tool, limits] = values else {
        return Err("请选择开发工具".into());
    };
    if !TOOLS.iter().any(|t| t.0 == tool) {
        return Err("工具未知".into());
    }
    let p: Policy = serde_json::from_str(limits)?;
    if !p.valid() {
        return Err("预算须为 1 到 1048576 MiB，闲置时间为 24、72 或 168 小时".into());
    }
    let _lock = MUTATION.lock().map_err(|_| "正在清理")?;
    save(&db(state)?, &format!("globalTool:{tool}"), &json!(p))
}

fn hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn matches_file(tool: &str, parts: &[&str]) -> bool {
    match (tool, parts) {
        ("Go", [a, b]) => {
            hex(a, 2)
                && b.starts_with(a)
                && b.strip_suffix("-a")
                    .or_else(|| b.strip_suffix("-d"))
                    .is_some_and(|s| hex(s, 64))
        }
        ("npm", ["content-v2", "sha512", a, b, c]) => hex(a, 2) && hex(b, 2) && hex(c, 124),
        ("pnpm", [v, "metadata" | "metadata-full", registry, rest @ ..]) => {
            v.strip_prefix('v')
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                && (registry.starts_with("https%3A+") || registry.starts_with("http%3A+"))
                && (matches!(rest,[f] if f.ends_with(".jsonl"))
                    || matches!(rest,[scope,f] if scope.starts_with('@') && f.ends_with(".jsonl")))
        }
        ("Node", [v, k]) => {
            let mut parts = v.split('-');
            let Some(ver) = parts.next().and_then(|s| s.strip_prefix('v')) else {
                return false;
            };
            hex(k, 8)
                && ver.split('.').count() == 3
                && ver.split('.').all(|s| s.parse::<u32>().is_ok())
                && matches!(parts.next(), Some("x64" | "arm64" | "ia32"))
                && parts.next().is_some_and(|h| hex(h, 8))
                && parts.next().is_none()
        }
        ("pip", ["http-v2", a, b, c, d, e, key]) => {
            let key = key.strip_suffix(".body").unwrap_or(key);
            hex(key, 56)
                && [a, b, c, d, e].iter().all(|s| hex(s, 1))
                && key.starts_with(&[*a, *b, *c, *d, *e].concat())
        }
        _ => false,
    }
}

fn visit(
    plan: &mut Plan,
    root: &Path,
    dir: &Path,
    tool: &str,
    cutoff: Option<SystemTime>,
    commit: bool,
    live: &impl Fn() -> bool,
) -> crate::Result<u64> {
    let pin = crate::scan::open(dir, true)?;
    let before = plan.files.len();
    let mut total = 0;
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for (n, entry) in entries.into_iter().enumerate() {
        if n % 128 == 0 && !live() {
            return Err("已暂停".into());
        }
        let path = entry.path();
        let Ok(m) = entry.metadata() else { continue };
        if m.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE) != 0 {
            continue;
        }
        let rel = path.strip_prefix(root)?;
        let parts: Vec<_> = rel.iter().map(|s| s.to_str().unwrap_or("")).collect();
        if m.is_dir() {
            let depth = match tool {
                "Go" | "Node" => 2,
                "pnpm" | "npm" => 5,
                _ => 7,
            };
            if parts.len() < depth
                && match tool {
                    "Go" => hex(parts[0], 2),
                    "Node" => parts[0].starts_with('v'),
                    "pnpm" => {
                        parts[0].starts_with('v')
                            && (parts.len() == 1
                                || matches!(parts[1], "metadata" | "metadata-full"))
                    }
                    "npm" => parts[0] == "content-v2",
                    _ => parts[0] == "http-v2",
                }
            {
                total += visit(plan, root, &path, tool, cutoff, commit, live)?;
            }
            continue;
        }
        if !matches_file(tool, &parts) {
            continue;
        }
        let Ok(h) = file(&path, false) else { continue };
        let info = crate::scan::standard(&h)?;
        if info.NumberOfLinks != 1 {
            continue;
        }
        total += u64::try_from(info.AllocationSize)?;
        let Some(cutoff) = cutoff else { continue };
        if m.modified()? > cutoff || m.file_attributes() & FILE_ATTRIBUTE_READONLY != 0 {
            continue;
        }
        // A locked file, extra stream or concurrent rewrite is never a candidate.
        if plan.bind_file(&path, commit, false, true).is_ok() {
            let bound = plan.handles.last().unwrap();
            if unique_id(bound)? != identity(&h)? || bound.metadata()?.modified()? > cutoff {
                return Err("缓存已变化，请复扫".into());
            }
        }
    }
    if before != plan.files.len() {
        plan.pins.push(pin)
    }
    Ok(total)
}
pub(super) fn collect(
    plan: &mut Plan,
    t: &Target,
    i: usize,
    p: Policy,
    commit: bool,
    live: &impl Fn() -> bool,
) -> crate::Result<()> {
    let tool = TOOLS[i].0;
    // An entry aging into the next minute must not invalidate an ongoing confirmation.
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs();
    let cutoff = Some(SystemTime::UNIX_EPOCH + Duration::from_secs((now / 3600 - p.hours) * 3600));
    let used = visit(plan, &t.path, &t.path, tool, cutoff, commit, live)?;
    let alert = exceeded(p, used, &t.path);
    plan.evidence = json!([tool, p]);
    plan.budget = json!({"tool":tool,"used":used,"cap":p.cap,"hours":p.hours,"alert":alert});
    plan.detail = format!(
        "仅处理 {} 小时未写入的独立缓存，保留安装环境、共享依赖和占用中的文件",
        p.hours
    );
    Ok(())
}
fn exceeded(p: Policy, used: u64, dir: &Path) -> bool {
    budget::pressure(
        &budget::Limits {
            hours: p.hours,
            cap: p.cap * MIB,
            reserve: 0,
            automatic: false,
        },
        used,
        dir,
    )
}

// Only saved limits take part in scheduled checks. Never generate a deletion
// plan during patrol. Re-arm the same reminder when usage goes below the cap.
pub(super) fn alerts(state: &Path, live: &impl Fn() -> bool) -> crate::Result<Vec<String>> {
    let c = db(state)?;
    if load(&c, "globalTool:")?.is_empty() {
        return Ok(vec![]);
    }
    check_limits(state, &root(state)?, live)
}
fn check_limits(
    state: &Path,
    local: &Path,
    live: &impl Fn() -> bool,
) -> crate::Result<Vec<String>> {
    let c = db(state)?;
    let mut notes = Vec::new();
    for (i, (tool, dir, _)) in TOOLS.into_iter().enumerate() {
        if !live() {
            break;
        }
        if load(&c, &format!("globalTool:{tool}"))?.is_empty() {
            continue;
        }
        let p = policy(state, i)?;
        let path = local.join(dir);
        let marker = format!("toolNotified:{tool}");
        let used = if path.try_exists()? {
            let _pins = crate::scan::local_directory(&path)?;
            visit(&mut Plan::default(), &path, &path, tool, None, false, live)?
        } else {
            0
        };
        if !exceeded(p, used, &path) {
            c.execute("DELETE FROM tree_review WHERE k=?", [marker])?;
        } else if load(&c, &marker)?.first() != Some(&json!(p)) {
            notes.push(format!(
                "缓存预算提醒 · {tool} 已用 {} MiB，预算 {} MiB，请在 AppData 清理中复扫",
                used / MIB,
                p.cap
            ));
            save(&c, &marker, &json!(p))?;
        }
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appdata_cache_formats_do_not_admit_dependency_stores() {
        let hash = "a".repeat(64);
        assert!(matches_file("Go", &["aa", &format!("{hash}-d")]));
        assert!(!matches_file("Go", &["ab", &format!("{hash}-d")]));
        assert!(matches_file(
            "npm",
            &["content-v2", "sha512", "ab", "ff", &"c".repeat(124)]
        ));
        assert!(!matches_file(
            "npm",
            &["node_modules", "sha512", "ab", "ff", &"c".repeat(124)]
        ));
        assert!(matches_file(
            "pnpm",
            &[
                "v12",
                "metadata-full",
                "https%3A+registry",
                "@scope",
                "dep.jsonl"
            ]
        ));
        assert!(!matches_file(
            "pnpm",
            &["v12", "store", "https%3A+registry", "dep.jsonl"]
        ));
        assert!(matches_file(
            "pip",
            &[
                "http-v2",
                "a",
                "a",
                "a",
                "a",
                "a",
                &format!("{}.body", "a".repeat(56))
            ]
        ));
        assert!(!matches_file("pip", &["wheels", "lib.whl"]));
        assert!(!matches_file("Node", &["v1-x64-12345678", "12345678"]));
    }
    #[test]
    fn appdata_cache_excludes_recent_busy_and_shared_and_rescans() -> crate::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = real(tmp.path())?;
        let dir = root.join("Temp/node-compile-cache");
        let unit = dir.join("v26.1.0-x64-12345678");
        fs::create_dir_all(&unit)?;
        for n in ["aaaaaaaa", "bbbbbbbb", "cccccccc", "dddddddd", "user.txt"] {
            let f = File::create(unit.join(n))?;
            f.set_len(65536)?;
            if n != "bbbbbbbb" {
                f.set_modified(SystemTime::now() - Duration::from_secs(2 * DAY))?
            }
        }
        fs::hard_link(unit.join("cccccccc"), root.join("shared"))?;
        let _lock = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(unit.join("dddddddd"))?;
        let t = Target {
            kind: Type::Tool(3),
            path: dir,
        };
        let run = |hours, commit| -> crate::Result<Plan> {
            let mut p = Plan::default();
            p.pin(&t.path)?;
            collect(&mut p, &t, 3, Policy { hours, cap: 1 }, commit, &|| true)?;
            p.account()?;
            Ok(p)
        };
        assert!(run(72, false)?.files.is_empty());
        let preview = run(24, false)?;
        assert_eq!(preview.files, vec![unit.join("aaaaaaaa")]);
        let expected = preview.row(&t);
        drop(preview);
        let p = run(24, true)?;
        assert_eq!(expected, p.row(&t));
        apply(&t, p, &|| true)?;
        assert!(run(24, false)?.files.is_empty());
        assert_eq!(fs::read_dir(unit)?.count(), 4);
        Ok(())
    }
    #[test]
    fn appdata_tool_patrol_only_reports_once_and_rearms() -> crate::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = real(tmp.path())?;
        let dir = root.join("go-build/aa");
        fs::create_dir_all(&dir)?;
        let file = dir.join(format!("{}-d", "a".repeat(64)));
        fs::write(&file, vec![42; 2 * 1024 * 1024])?;
        let run = || check_limits(&root, &root, &|| true);
        assert!(run()?.is_empty());
        configure(&root, &["Go".into(), r#"{"cap":1,"hours":24}"#.into()])?;
        assert_eq!(run()?.len(), 1);
        assert!(run()?.is_empty());
        assert_eq!(fs::metadata(&file)?.len(), 2 * MIB);
        fs::write(&file, b"smaller")?;
        assert!(run()?.is_empty());
        fs::write(&file, vec![42; 2 * 1024 * 1024])?;
        assert_eq!(run()?.len(), 1);
        Ok(())
    }
    #[test]
    fn appdata_cache_budget_persists_but_never_authorizes_auto_cleanup() -> crate::Result<()> {
        let tmp = tempfile::tempdir()?;
        let set = |s: &str| configure(tmp.path(), &["Go".into(), s.into()]);
        assert!(set(r#"{"hours":1,"cap":1}"#).is_err());
        assert!(set(r#"{"hours":24,"cap":1,"automatic":true}"#).is_err());
        set(r#"{"hours":72,"cap":64}"#)?;
        let l = policy(tmp.path(), 0)?;
        assert_eq!((l.hours, l.cap), (72, 64));
        assert_eq!(policy(tmp.path(), 1)?.hours, 24);
        assert!(load(&db(tmp.path())?, "budget")?.is_empty());
        Ok(())
    }
}
