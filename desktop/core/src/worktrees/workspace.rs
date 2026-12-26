//! Workspace residue. Only rules can nominate a directory for automatic removal.
//! All executable paths come from the local inventory, never from model text.
use super::*;
use std::collections::{BTreeSet, HashSet};
#[path = "budget.rs"]
pub mod budget;
#[path = "artifacts.rs"]
mod artifacts;
#[path = "appdata.rs"]
pub mod appdata;
#[path = "projects.rs"]
pub mod projects;
#[path = "rust_cache.rs"]
mod rust_cache;
#[path = "storage.rs"]
pub(in crate::worktrees::patrol) mod storage;
const DAY: u64 = 86400;
const COPY: &str = "临时项目副本";
const BROWSER: &str = "浏览器测试环境";
const RUST: &str = "Rust 构建缓存";
const GO: &str = "Go 构建缓存";
const PYTHON: &str = "Python 字节码";
const NODE: &str = "npm 依赖";
const TOOL: &str = "开发工具缓存";

#[test]
fn nested_junction_and_primary_alias_never_authorize_cleanup() -> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let repo = tmp.path().join("primary");
    let cache = repo.join("__pycache__");
    fs::create_dir_all(cache.join("inner"))?;
    let outside = repo.join("protected");
    fs::write(&outside, "keep")?;
    let alias = tmp.path().join("alias");
    crate::file_checks::junction(&alias, &repo)?;
    assert!(checked_dir(&alias.join("__pycache__")).is_err());
    crate::file_checks::junction(&cache.join("inner/other"), &repo)?;
    assert!(inventory(&cache, &|| true).is_err());
    assert!(idle(&cache, Duration::ZERO, 100).is_err());
    assert_eq!(fs::read_to_string(outside)?, "keep");
    Ok(())
}

#[test]
fn nested_symlink_is_never_followed() -> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let cache = tmp.path().join("__pycache__");
    fs::create_dir(&cache)?;
    let outside = tmp.path().join("protected");
    fs::write(&outside, "keep")?;
    std::os::windows::fs::symlink_file(&outside, cache.join("other.pyc"))?;
    assert!(inventory(&cache, &|| true).is_err());
    assert!(idle(&cache, Duration::ZERO, 100).is_err());
    assert_eq!(fs::read_to_string(outside)?, "keep");
    Ok(())
}

fn name(p: &Path) -> &str {
    p.file_name().and_then(|x| x.to_str()).unwrap_or("")
}
fn display(p: &Path) -> String {
    p.to_string_lossy().trim_start_matches(r"\\?\").to_string()
}
fn excluded(n: &str) -> bool {
    matches!(
        n.to_ascii_lowercase().as_str(),
        ".git"
            | "backup"
            | "backups"
            | "archive"
            | "archives"
            | "recovery"
            | "restore"
            | "rollback"
            | "appdata"
            | "userdata"
            | "user data"
            | "ebwebview"
            | ".venv"
            | "venv"
            | "site-packages"
            | "$recycle.bin"
            | "system volume information"
            | "program files"
            | "windows"
            | "registry"
            | "vendor"
            | ".pnpm"
    ) || n.starts_with("rollback-")
}
fn kind(p: &Path, repo: &Path) -> Option<&'static str> {
    if let Some(k) = storage::generated(p, repo) {
        return Some(k);
    }
    let n = name(p);
    let temp = p.strip_prefix(repo).ok()?.components().any(|c| {
        matches!(
            c.as_os_str().to_str(),
            Some("target" | "artifacts" | "tmp" | ".scratch" | ".tmp")
        )
    });
    if matches!(
        n,
        ".pytest_cache"
            | ".ruff_cache"
            | ".mypy_cache"
            | ".vite"
            | ".vite-temp"
            | ".vitest"
            | ".vitest-cache"
            | ".turbo"
    ) {
        return Some(TOOL);
    }
    // A project copy with a real Cargo target may contain unique outputs.
    // Inspect its children instead of covering them with a parent deletion.
    if rust_cache::cargo(p) && p.join("target").try_exists().unwrap_or(true)
        || p.join("node_modules").is_dir()
    {
        return None;
    }
    if n == "__pycache__" {
        return Some(PYTHON);
    }
    if n == "node_modules" && p.join(".package-lock.json").is_file() {
        return Some(NODE);
    }
    if temp && matches!(n, "go-build" | "go-review-cache") && p.join("README").is_file() {
        return Some(GO);
    }
    if (n.contains("profile") || n.ends_with("-check"))
        && p.join("Local State").is_file()
        && p.join("Default").is_dir()
    {
        return Some(BROWSER);
    }
    if temp
        && !matches!(n, "target" | "artifacts" | "tmp" | ".scratch" | ".tmp")
        && (p.join("Cargo.toml").is_file() && p.join("Cargo.lock").is_file()
            || p.join("package.json").is_file() && p.join("public").is_dir()
            || p.join("go.mod").is_file())
        && (p.with_extension("tar").is_file()
            || n.starts_with("merged")
            || n.starts_with("candidate-")
            || n.starts_with("snapshot-")
            || n.starts_with("committed-")
            || n.ends_with("-check")
            || n.ends_with("-validation")
            || n.starts_with("rehearse-")
            || n.starts_with("audit")
            || n == "commit-candidate")
    {
        return Some(COPY);
    }
    None
}
struct Inventory {
    ids: BTreeMap<PathBuf, [u32; 3]>,
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    bytes: u64,
    allocations: Vec<(u64, u64)>,
    stamp: String,
    latest: SystemTime,
    earliest_file: SystemTime,
}
fn inventory(root: &Path, live: &impl Fn() -> bool) -> R<Inventory> {
    inspect_tree(root, live, false)
}
fn inspect_tree(root: &Path, live: &impl Fn() -> bool, selective: bool) -> R<Inventory> {
    let mut ids = BTreeMap::new();
    let mut files = vec![];
    let mut allocations = vec![];
    let mut dirs = vec![];
    let mut todo = vec![root.to_owned()];
    let mut bytes = 0;
    let mut latest = SystemTime::UNIX_EPOCH;
    let mut earliest_file = SystemTime::now();
    let mut digest = Sha256::new();
    while let Some(p) = todo.pop() {
        if (files.len() + dirs.len()) % 512 == 0 && !live() {
            return Err("已暂停".into());
        }
        if files.len() + dirs.len() > 250000 {
            return Err("目录过大".into());
        }
        let meta = fs::symlink_metadata(&p).map_err(|_| "目录已变化")?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || name(&p).eq_ignore_ascii_case(".git")
            || name(&p).is_empty()
        {
            return Err("含链接或嵌套仓库".into());
        }
        // Selective Cargo cleanup handles shared files separately, including
        // retained metadata. Whole-directory cleanup must reject every alias.
        if !selective || meta.is_dir() {
            let h = file(&p, false)?;
            let id = unique_id(&h)?;
            if !meta.is_dir() {
                let info = crate::scan::standard(&h).map_err(|_| "磁盘占用未知")?;
                allocations.push((
                    meta.len(),
                    u64::try_from(info.AllocationSize).map_err(|_| "分配量未知")?,
                ));
            }
            for n in id {
                digest.update(n.to_le_bytes());
            }
            ids.insert(p.clone(), id);
        }
        latest = latest.max(meta.modified().map_err(|_| "时间未知")?);
        digest.update(p.to_str().ok_or("路径不可读")?.as_bytes());
        digest.update(meta.last_write_time().to_le_bytes());
        digest.update(meta.len().to_le_bytes());
        if meta.is_dir() {
            let mut children = fs::read_dir(&p)
                .map_err(|_| "目录不可读")?
                .map(|e| e.map(|v| v.path()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "目录不可读")?;
            children.sort();
            todo.extend(children);
            dirs.push(p);
        } else {
            earliest_file = earliest_file.min(meta.modified().map_err(|_| "时间未知")?);
            bytes += meta.len();
            files.push(p)
        }
    }
    Ok(Inventory {
        allocations,
        ids,
        files,
        dirs,
        bytes,
        latest,
        earliest_file,
        stamp: format!("{:x}", digest.finalize()),
    })
}
fn tracked(repo: &Path, p: &Path) -> R<()> {
    let rel = p
        .strip_prefix(repo)
        .map_err(|_| "越界")?
        .to_str()
        .ok_or("路径")?;
    if rel.is_empty()
        || !git(repo, &["--literal-pathspecs", "ls-files", "-z", "--", rel])?.is_empty()
    {
        return Err("包含 Git 跟踪文件".into());
    }
    Ok(())
}
// Git blob identity for Windows checkouts, without running repository filters.
fn lf_blob(f: &Path) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA1_ALG_HANDLE, BCryptHash};
    if fs::metadata(f).ok()?.len() > 16 * 1024 * 1024 {
        return None;
    }
    let raw = fs::read(f).ok()?;
    if raw.contains(&0) || !raw.windows(2).any(|s| s == b"\r\n") {
        return None;
    }
    let mut bytes = Vec::with_capacity(raw.len());
    for (i, &b) in raw.iter().enumerate() {
        if b != b'\r' || raw.get(i + 1) != Some(&b'\n') {
            bytes.push(b)
        }
    }
    let mut blob = format!("blob {}\0", bytes.len()).into_bytes();
    blob.extend(bytes);
    let mut out = [0u8; 20];
    if unsafe {
        BCryptHash(
            BCRYPT_SHA1_ALG_HANDLE,
            std::ptr::null(),
            0,
            blob.as_ptr(),
            blob.len() as u32,
            out.as_mut_ptr(),
            20,
        )
    } != 0
    {
        return None;
    }
    Some(out.iter().map(|b| format!("{b:02x}")).collect())
}
fn copied(repo: &Path, p: &Path, inv: &Inventory) -> R<Vec<String>> {
    // Check complete source files against accessible Git history, not just filenames.
    let known = git(
        repo,
        &["rev-list", "--all", "--objects", "--no-object-names"],
    )?;
    let hashes = known.lines().collect::<HashSet<_>>();
    let mut src = vec![];
    let mut extra = vec![];
    for f in &inv.files {
        let rel = f.strip_prefix(p).unwrap();
        let display = rel.to_string_lossy().replace('\\', "/");
        if display.starts_with("target/")
            && p.join("Cargo.toml").is_file()
            && p.join("target/.rustc_info.json").is_file()
        {
            if display.starts_with("target/debug/")
                || display.starts_with("target/release/")
                || matches!(
                    display.as_str(),
                    "target/CACHEDIR.TAG" | "target/.rustc_info.json"
                )
            {
                continue;
            }
        }
        if rel.components().any(|s| {
            matches!(
                s.as_os_str().to_str(),
                Some("node_modules" | "__pycache__" | "go-build" | "go-review-cache")
            )
        }) {
            return Err("副本内含需独立核验的开发缓存".into());
        }
        if display.starts_with("desktop/ui/dist/")
            && p.join("desktop/ui/package.json").is_file()
            && matches!(
                f.extension().and_then(|s| s.to_str()),
                Some("css" | "js" | "html")
            )
        {
            continue;
        }
        if display.starts_with("desktop/shell/gen/schemas/")
            && matches!(
                name(f),
                "acl-manifests.json"
                    | "capabilities.json"
                    | "desktop-schema.json"
                    | "windows-schema.json"
            )
        {
            continue;
        }
        if display == "core-test.log" {
            continue;
        }
        src.push(f);
    }
    if src.len() < 3 || src.len() > 5000 {
        return Err("副本来源不明".into());
    }
    for paths in src.chunks(32) {
        let labels = paths.iter().map(|f| display(f)).collect::<Vec<_>>();
        let mut args = vec!["hash-object", "--no-filters", "--"];
        args.extend(labels.iter().map(String::as_str));
        let out = git(repo, &args)?;
        if out.lines().count() != paths.len() {
            return Err("源文件未核实".into());
        }
        for (h, f) in out.lines().zip(paths) {
            if !hashes.contains(h) && !lf_blob(f).is_some_and(|x| hashes.contains(x.as_str())) {
                extra.push(f.strip_prefix(p).unwrap().to_string_lossy().into_owned())
            }
        }
    }
    Ok(extra)
}
fn proof(repo: &Path, p: &Path, k: &str, inv: &Inventory) -> R<Vec<String>> {
    let n = name(p);
    if inv.files.is_empty() {
        return Err("空目录".into());
    }
    if storage::opt_in(k) {
        return storage::proven(k, p, inv)
            .then(Vec::new)
            .ok_or("缓存结构不匹配".into());
    }
    if inv.files.iter().any(|f| storage::review_kind(f).is_some()) {
        return Err("混有应单独审查的文件".into());
    }
    if k == COPY {
        let pointer = p.parent().unwrap().join("candidate.json");
        if n.starts_with("candidate-") && pointer.try_exists().unwrap_or(true) {
            let v: Value = serde_json::from_slice(&fs::read(pointer).map_err(|_| "发布状态未知")?)
                .map_err(|_| "发布状态未知")?;
            let current = Path::new(v["candidate"].as_str().ok_or("发布状态未知")?);
            if norm(current) == norm(p) || current.file_name() == p.file_name() {
                return Err("正在使用的发布副本".into());
            }
        }
        return copied(repo, p, inv);
    }
    let valid = match k {
        BROWSER => {
            // Require a project test launch reference or the specific timestamped
            // measurement harness. Do not select ordinary browsing profiles.
            let mut dirs = vec![repo.join("scripts"), p.parent().unwrap().to_owned()];
            if let Some(q) = p.parent().and_then(Path::parent) {
                if q.starts_with(repo) {
                    dirs.push(q.to_owned())
                }
            }
            !inv.files.iter().any(|f| {
                matches!(
                    name(f),
                    "Bookmarks" | "Login Data" | "Web Data" | "Cookies" | "History"
                ) && f.metadata().map_or(true, |m| m.len() > 0)
            }) && (p.starts_with(repo.join("artifacts"))
                || n == "browser-profile"
                || n == "hardware-profile")
                && dirs.into_iter().any(|dir| {
                    if crate::scan::local_directory(&dir).is_err() {
                        return false;
                    }
                    fs::read_dir(dir)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .take(500)
                        .any(|e| {
                            let f = e.path();
                            if !matches!(
                                f.extension().and_then(|s| s.to_str()),
                                Some("js" | "cjs" | "mjs" | "ts" | "py")
                            ) || !e.file_type().is_ok_and(|t| t.is_file())
                                || !e.metadata().is_ok_and(|m| m.len() < 512000)
                            {
                                return false;
                            }
                            fs::read_to_string(f).is_ok_and(|s| {
                                s.contains("--user-data-dir")
                                    && (s.contains(n)
                                        || n.strip_prefix("profile-").is_some_and(|t| {
                                            t.len() == 13 && t.bytes().all(|c| c.is_ascii_digit())
                                        }) && s.contains("profile-")
                                            && p.starts_with(repo.join("artifacts")))
                            })
                        })
                })
                && fs::read_to_string(p.join("Local State"))
                    .ok()
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    .is_some_and(|v| {
                        v.pointer("/profile/info_cache")
                            .and_then(Value::as_object)
                            .is_none_or(|m| {
                                m.values().all(|i| {
                                    i["user_name"].as_str().unwrap_or("").is_empty()
                                        && i["gaia_id"].as_str().unwrap_or("").is_empty()
                                })
                            })
                    })
        }
        TOOL => match n {
            ".pytest_cache" | ".ruff_cache" | ".mypy_cache" => p.join("CACHEDIR.TAG").is_file(),
            _ => {
                name(p.parent().unwrap()) == "node_modules"
                    && inv.files.iter().all(|f| {
                        matches!(
                            f.extension().and_then(|s| s.to_str()),
                            Some("js" | "map" | "mjs" | "json" | "ts" | "lock" | "css")
                        )
                    })
            }
        },
        _ => false,
    };
    if valid {
        Ok(vec![])
    } else {
        Err("缺少可重建证据".into())
    }
}

pub fn selected(state: &Path, row: &Value, live: &impl Fn() -> bool) -> crate::Result<()> {
    let repo = Path::new(row["repo"].as_str().ok_or("项目失效")?);
    selected_scoped(state, row, repo, live)
}
pub fn selected_scoped(
    state: &Path,
    row: &Value,
    scope: &Path,
    live: &impl Fn() -> bool,
) -> crate::Result<()> {
    if row["eligible"] != true || row["pending"] == true || !row["kind"].is_string() {
        return Err("不符合清理规则".into());
    }
    if row["artifact"] == true {
        return artifacts::remove(state, row, scope, live);
    }
    if row["cache"] == true {
        return rust_cache::remove(state, row, scope, live);
    }
    if !checked_dir(Path::new(row["repo"].as_str().ok_or("项目失效")?))?
        .starts_with(checked_dir(scope)?)
    {
        return Err("授权范围已变化".into());
    }
    remove(state, row, false, live)
}
fn remove(state: &Path, row: &Value, manual: bool, live: &impl Fn() -> bool) -> crate::Result<()> {
    let raw = row["path"].as_str().ok_or("目录失效")?;
    let dir = checked_dir(Path::new(raw))?;
    let repo = checked_dir(Path::new(row["repo"].as_str().ok_or("项目失效")?))?;
    let _parents = crate::scan::local_directory(dir.parent().ok_or("无父目录")?)?;
    let k = row["kind"].as_str().ok_or("类型失效")?;
    if !dir.starts_with(&repo)
        || dir == repo
        || key(&dir)? != serde_json::from_value::<[u32; 3]>(row["key"].clone())?
        || matches!(k, GO | NODE | PYTHON)
        || kind(&dir, &repo) != Some(k)
        || !live()
    {
        return Err("目录身份已变化".into());
    }
    guard(state, &dir)?;
    tracked(&repo, &dir)?;
    let inv = inventory(&dir, live)?;
    if json!(inv.stamp) != row["facts"]["stamp"]
        || (!proof(&repo, &dir, k, &inv)?.is_empty() && !manual)
    {
        return Err("文件变化或仍有独有文件".into());
    }
    let grace = Duration::from_secs(if k == BROWSER { 7 * DAY } else { DAY });
    if inv.latest.elapsed().unwrap_or_default() < grace {
        return Err("近期仍有工作".into());
    }
    let check = if storage::opt_in(k) {
        dir.ancestors()
            .nth(if k == storage::WEB { 3 } else { 2 })
            .ok_or("构建目录未知")?
    } else {
        &dir
    };
    resources(state, check, live)?;
    if idle(&dir, grace, 250000)?.0 != inv.bytes {
        return Err("占用或文件变化".into());
    }
    let _mutation = MUTATION.lock().map_err(|_| "保护不可用")?;
    guard(state, &dir)?;
    if load(&db(state)?, "h")?.contains(&row["token"]) || !live() {
        return Err("已暂时保留或暂停".into());
    }
    tracked(&repo, &dir)?;
    if key(&dir)? != serde_json::from_value::<[u32; 3]>(row["key"].clone())?
        || inventory(&dir, live)?.stamp != inv.stamp
    {
        return Err("复核变化".into());
    }
    let mut record = json!({"kind":k,"path":raw,"repo":row["repo"],"branch":"","branchDeleted":false,"branchReason":if manual{"用户确认删除"}else{"按 Workspace 规则回收"},"pending":true,"bytes":inv.bytes,"time":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs()});
    let fence = journal::Fence::begin(state, &repo, &dir, &mut record)?;
    let before = available(&dir);
    // Only remove the enumerated files. A concurrently added file leaves a
    // nonempty parent and an interrupted record. Never follow a substituted link.
    for (i, p) in inv.files.iter().chain(inv.dirs.iter().rev()).enumerate() {
        if !live() {
            return Err("已中断，详情见回收记录".into());
        }
        let _pins = crate::scan::local_directory(p.parent().ok_or("父目录未知")?)?;
        let h = file(p, true)?;
        let m = h.metadata()?;
        if inv.ids.get(p) != Some(&unique_id(&h)?)
            || m.is_dir() != (i >= inv.files.len())
            || !m.is_dir() && m.modified()? > inv.latest
        {
            return Err("文件已变化".into());
        }
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        if unsafe {
            SetFileInformationByHandle(
                h.as_raw_handle() as _,
                FileDispositionInfo,
                &info as *const _ as _,
                std::mem::size_of_val(&info) as _,
            )
        } == 0
        {
            return Err("删除中断，详情见回收记录".into());
        }
    }
    if dir.try_exists()? {
        return Err("目录仍存在".into());
    }
    record["freed"] = json!(
        before
            .zip(available(dir.parent().unwrap()))
            .map(|(a, b)| b - a)
    );
    fence.finish(state, record)?;
    Ok(())
}
pub(super) fn manual(
    state: &Path,
    row: &Value,
    live: impl Fn() -> bool,
    confirm: impl FnOnce(&str) -> bool,
) -> crate::Result<bool> {
    if row["pending"] != true || row["kind"] != COPY {
        return Err("仅待确认的临时副本可手动删除".into());
    }
    if !confirm(&format!(
        "永久删除整个临时副本 {}？\n{} 个文件，{} 字节。可能丢失独有文件，无法撤销。\n需核对的文件示例：{}",
        row["path"], row["facts"]["files"], row["facts"]["bytes"], row["reviewPaths"]
    )) {
        return Ok(false);
    }
    remove(state, row, true, &live)?;
    Ok(true)
}
pub fn scan(
    state: &Path,
    roots: &[PathBuf],
    execute: bool,
    live: impl Fn() -> bool,
) -> crate::Result<Vec<String>> {
    journal::batch(|| scan_inner(state, roots, execute, live))
}
fn scan_inner(
    state: &Path,
    roots: &[PathBuf],
    execute: bool,
    live: impl Fn() -> bool,
) -> crate::Result<Vec<String>> {
    let data = panel(state)?;
    let keep = data["items"]
        .as_array()
        .ok_or("工作区不可用")?
        .iter()
        .filter(|v| v["kind"].is_null() && (v["eligible"] == true || v["held"] == true))
        .filter_map(|v| v["path"].as_str().map(|p| norm(Path::new(p))))
        .collect::<Vec<_>>();
    let c = db(state)?;
    let rules = load(&c, "p")?;
    let holds = load(&c, "h")?;
    let mut projects = projects::Index::default();
    let mut space = storage::Index::default();
    let mut releases = BTreeSet::new();
    let mut found = Vec::new();
    let mut notes = Vec::new();
    let mut visited = BTreeSet::new();
    let mut todo = vec![];
    let mut sorted = roots.to_vec();
    sorted.sort_by_key(|r| std::cmp::Reverse(r.components().count()));
    for r in sorted {
        let r = checked_dir(&r)?;
        todo.push((r, None::<PathBuf>))
    }
    let mut index = BTreeMap::<PathBuf, Vec<String>>::new();
    while let Some((dir, mut project)) = todo.pop() {
        if visited.len() % 128 == 0 && !live() {
            return Err("已暂停".into());
        }
        if !visited.insert(dir.clone())
            || excluded(name(&dir))
            || !fs::symlink_metadata(&dir)
                .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        {
            continue;
        }
        let low = norm(&dir);
        let has_git = !matches!(fs::symlink_metadata(dir.join(".git")),Err(e) if e.kind()==std::io::ErrorKind::NotFound);
        projects.observe(&dir, project.as_deref(), roots, has_git);
        if keep.iter().any(|k| low.starts_with(k)) {
            continue;
        }
        if has_git {
            let registration = rust_cache::registration(&dir, roots);
            if registration.is_err()
                || !git(&dir, &["rev-parse", "--show-toplevel"])
                    .ok()
                    .and_then(|v| real(Path::new(&v)).ok())
                    .is_some_and(|p| p == dir)
            {
                // Broken worktree. Only probe fixed Cargo cache locations, never
                // traverse a historical pointer or borrow the parent Git index.
                for profile in ["debug", "release"] {
                    for kind in ["incremental", "build"] {
                        let path = dir.join("target").join(profile).join(kind);
                        if !rules.iter().any(|r| matches(r, &path))
                            && !roots.iter().any(|r| norm(r).starts_with(norm(&path)))
                            && visited.insert(path.clone())
                            && let Some(row) = rust_cache::preview(
                                &dir,
                                &path,
                                roots,
                                true,
                                &mut projects.shared,
                                &mut space,
                                &live,
                            )
                        {
                            found.push(row);
                        }
                    }
                }
                continue;
            }
            project = Some(dir.clone());
        }
        if let Some(repo) = &project
            && matches!(name(&dir), "incremental" | "build")
            && dir.parent().is_some_and(|p| {
                matches!(name(p), "debug" | "release")
                    && p.parent().is_some_and(|t| name(t) == "target")
            })
        {
            if !rules.iter().any(|r| matches(r, &dir))
                && !roots.iter().any(|r| norm(r).starts_with(&low))
                && let Some(row) = rust_cache::preview(
                    repo,
                    &dir,
                    roots,
                    false,
                    &mut projects.shared,
                    &mut space,
                    &live,
                )
            {
                // A new selective policy is opt-in. Existing background grants
                // never silently expand to these plans.
                found.push(row);
            }
            continue;
        }
        if let Some(repo) = &project
            && repo != &dir
            && let Some(k) = kind(&dir, repo)
        {
            if roots.iter().any(|p| norm(p).starts_with(&low))
                || rules.iter().any(|r| matches(r, &dir))
            {
                continue;
            }
            if matches!(k, GO | NODE | PYTHON) {
                if let Some(row) = rust_cache::preview(
                    repo,
                    &dir,
                    roots,
                    false,
                    &mut projects.shared,
                    &mut space,
                    &live,
                ) {
                    found.push(row);
                }
                continue;
            }
            if !index.contains_key(repo) {
                let Ok(s) = git(repo, &["ls-files", "-z"]) else {
                    continue;
                };
                index.insert(
                    repo.clone(),
                    s.split_terminator('\0').map(|s| s.to_lowercase()).collect(),
                );
            }
            let relative = dir
                .strip_prefix(repo)?
                .to_string_lossy()
                .replace('\\', "/")
                .to_lowercase();
            let prefix = format!("{relative}/");
            if index[repo]
                .iter()
                .any(|s| s == &relative || s.starts_with(&prefix))
            {
                continue;
            }
            let inv = match inventory(&dir, &live) {
                Ok(inv) => inv,
                Err(reason) => {
                    space.partial = true;
                    if execute {
                        skipped(state, &display(&dir), &reason)?;
                    }
                    notes.push(format!("{} · {reason}", display(&dir)));
                    continue;
                }
            };
            if k == COPY
                && inv.dirs.iter().any(|p| {
                    matches!(
                        name(p),
                        "node_modules" | "__pycache__" | "go-build" | "go-review-cache"
                    )
                })
            {
                if let Ok(children) = fs::read_dir(&dir) {
                    todo.extend(
                        children
                            .flatten()
                            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                            .map(|e| (e.path(), project.clone())),
                    );
                }
                continue;
            }
            for (p, (logical, n)) in inv.files.iter().zip(&inv.allocations) {
                space.observe(p, k, inv.ids[p], *logical, *n, false);
            }
            let age = inv.latest.elapsed().unwrap_or_default().as_secs();
            if age < if k == BROWSER { 7 * DAY } else { DAY } {
                continue;
            }
            let Ok(extra) = proof(repo, &dir, k, &inv) else {
                continue;
            };
            let Ok(id) = key(&dir) else { continue };
            let token = hash(&json!([dir, id, k, inv.stamp]));
            let pending = !extra.is_empty();
            if storage::opt_in(k) {
                let root = dir
                    .ancestors()
                    .nth(if k == storage::WEB { 3 } else { 2 })
                    .ok_or("未找到构建根目录")?;
                if let Err(why) = resources(state, root, &live)
                    .and_then(|_| idle(&dir, Duration::from_secs(DAY), 250000).map(|_| ()))
                {
                    notes.push(format!("{} · {why}", display(&dir)));
                    continue;
                }
            }
            let reason = if pending {
                "存在未匹配的本地内容，请确认是否保留"
            } else if k == COPY {
                "源码已有副本，闲置超过 24 小时"
            } else if k == BROWSER {
                "临时测试环境已闲置 7 天"
            } else {
                "可再生缓存已闲置 24 小时"
            };
            let mut row = json!({"kind":k,"path":display(&dir),"repo":display(repo),"head":"","branch":name(&dir),"target":"","reason":reason,"key":id,"token":token,"pending":pending,"eligible":!pending,"reviewPaths":extra.iter().take(6).collect::<Vec<_>>(),"facts":{"files":inv.files.len(),"bytes":inv.bytes,"stamp":inv.stamp,"types":[]}});
            row["facts"]["estimate"] = json!(if pending {
                0
            } else {
                inv.allocations.iter().map(|(_, n)| n).sum::<u64>()
            });
            if execute && !storage::opt_in(k) && !pending && !holds.contains(&row["token"]) {
                match remove(state, &row, false, &live) {
                    Ok(()) => {
                        notes.push(format!("{} · 已移除，{}", display(&dir), k));
                        continue;
                    }
                    Err(e) => {
                        skipped(state, &display(&dir), &e.to_string())?;
                        row["eligible"] = json!(false);
                        row["reason"] = json!(format!("已跳过 · {e}"));
                        notes.push(format!("{} · {e}", display(&dir)))
                    }
                }
            }
            found.push(row);
            continue;
        }
        let Ok(children) = fs::read_dir(&dir) else {
            projects.partial = true;
            continue;
        };
        for (i, entry) in children.enumerate() {
            if i % 512 == 0 && !live() {
                return Err("已暂停".into());
            }
            let Ok(e) = entry else {
                space.partial = true;
                continue;
            };
            let Ok(ty) = e.file_type() else {
                space.partial = true;
                continue;
            };
            let p = e.path();
            if !ty.is_dir() {
                if ty.is_file() {
                    space.standalone(&p);
                    if let Some(repo) = &project {
                        artifacts::observe(&mut releases, repo, &p);
                    }
                }
                continue;
            }
            if name(&dir) == "node_modules" && !name(&p).starts_with(".vit") {
                continue;
            }
            todo.push((p, project.clone()));
        }
    }
    if !live() {
        return Err("已暂停".into());
    }
    let mut retention = vec![];
    for (repo, base) in releases {
        match artifacts::preview(&repo, &base, roots, &mut retention, &live) {
            Ok(rows) => found.extend(rows),
            Err(_) => space.partial = true,
        }
    }
    let ledger = crate::coordinator::Ledger::open(state)?;
    for item in &mut found {
        if item["cache"] != true {
            continue;
        }
        let Some(written) = item["facts"]["written"].as_i64() else {
            continue;
        };
        let path = Path::new(item["path"].as_str().ok_or("目录失效")?);
        match crate::scan::local_directory(path)
            .and_then(|pins| ledger.cache_origin(&pins, written))
        {
            Ok(Some((task, lease, end))) => {
                item["origin"] =
                    json!({"task":task,"lease":lease,"ended":end,"output":item["key"]});
            }
            Ok(None) => {}
            Err(_) => {
                item["eligible"] = json!(false);
                item["facts"]["estimate"] = json!(0);
                item["reason"] = json!("任务正在使用或租约状态未知");
            }
        }
    }
    for row in &mut found {
        if holds.contains(&row["token"]) {
            row["held"] = json!(true);
        }
    }
    let projects_partial = projects.partial;
    let mut groups = projects.build(roots, &data, &found, &live)?;
    projects::enrich(state, &mut groups, &live)?;
    if !live() {
        return Err("已暂停".into());
    }
    // One atomic snapshot, split below the per-record DPAPI limit.
    let tx = c.unchecked_transaction()?;
    projects::commit(&tx, groups, roots)?;
    space.partial |= projects_partial;
    let mut snapshot = space.snapshot(&found);
    snapshot["retention"] = json!(retention);
    save(&tx, "volumes", &snapshot)?;
    tx.execute("DELETE FROM tree_review WHERE k LIKE 'workspace%'", [])?;
    for (i, chunk) in found.chunks(16).enumerate() {
        save(&tx, &format!("workspace{i}"), &json!(chunk))?;
    }
    tx.commit()?;
    Ok(notes)
}
