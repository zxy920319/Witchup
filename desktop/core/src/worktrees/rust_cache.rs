//! Selective build and dependency cleanup. No path supplied by a
//! renderer, Git pointer or compiler output becomes a deletion target.
use super::*;
use std::io::Read;
#[path = "dependencies.rs"]
mod dependencies;
use dependencies::family;

fn ordinary(p: &Path) -> bool {
    fs::symlink_metadata(p)
        .is_ok_and(|m| m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
}
fn line(p: &Path) -> Option<String> {
    let mut s = String::new();
    crate::scan::open(p, false)
        .ok()?
        .take(4097)
        .read_to_string(&mut s)
        .ok()?;
    (s.len() <= 4096 && s.lines().count() == 1).then(|| s.trim_end().to_owned())
}
fn pointer(s: &str) -> PathBuf {
    norm(Path::new(&s.replace('/', "\\")))
}

// Only examine the registration under an authorized, local main repository.
// A historical path is text for comparison, never a fallback for opening files.
pub(super) fn registration(dir: &Path, roots: &[PathBuf]) -> Result<(), &'static str> {
    let dot = dir.join(".git");
    let bad = "Git 登记异常或超出授权范围，仅盘点缓存";
    if fs::symlink_metadata(&dot)
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
    {
        return Ok(());
    }
    let raw = line(&dot).ok_or(bad)?;
    let link = pointer(raw.strip_prefix("gitdir: ").ok_or(bad)?);
    let common = link.parent().and_then(Path::parent).ok_or(bad)?;
    if !link.is_absolute() || name(common) != ".git" || name(link.parent().unwrap()) != "worktrees"
    {
        return Err(bad);
    }
    let root = common.parent().ok_or(bad)?;
    let migrated = "Git 登记路径失效或超出授权，仅盘点缓存";
    if !roots.iter().any(|r| root.starts_with(norm(r))) {
        return Err(migrated);
    }
    let _pins = crate::scan::local_directory(&link).map_err(|_| migrated)?;
    if line(&link.join("commondir")).as_deref() != Some("../..")
        || pointer(&line(&link.join("gitdir")).ok_or(bad)?) != norm(&dot)
        || !ordinary(&link.join("index"))
    {
        return Err(bad);
    }
    Ok(())
}

pub(super) fn primary(dir: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let dot = dir.join(".git");
    let admin = if registration(dir, roots).is_ok() {
        if !ordinary(&dot) {
            return Some(dir.to_owned());
        }
        pointer(line(&dot)?.strip_prefix("gitdir: ")?)
    } else {
        relocated(dir, roots).ok()?
    };
    let root = checked_dir(admin.ancestors().nth(3)?).ok()?;
    roots
        .iter()
        .any(|r| norm(&root).starts_with(norm(r)))
        .then_some(root)
}

pub(super) fn cargo(root: &Path) -> bool {
    ordinary(&root.join("Cargo.toml")) && ordinary(&root.join("Cargo.lock"))
}
fn layout(dir: &Path) -> Option<(&Path, &Path)> {
    let profile = dir.parent()?;
    if family(dir) != RUST {
        return Some((profile, profile));
    }
    let target = profile.parent()?;
    let root = target.parent()?;
    (matches!(name(dir), "build" | "incremental")
        && matches!(name(profile), "debug" | "release")
        && name(target) == "target"
        && cargo(root)
        && ordinary(&target.join(".rustc_info.json")))
    .then_some((root, profile))
}

// The first two path components identify a compilation unit. Reject the
// entire unit for unrecognised content. Cargo may hard-link metadata
// into the incremental session. Such links are never deletion targets.
fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
fn code(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

pub(super) fn session(unit: &Path, entries: &[&Path]) -> bool {
    let Some((package, id)) = unit.parent().map(name).and_then(|n| n.rsplit_once('-')) else {
        return false;
    };
    let Some(session) = name(unit).strip_prefix("s-") else {
        return false;
    };
    let mut parts = session.split('-');
    slug(package)
        && id.len() == 13
        && code(id)
        && [10, 7, 25]
            .into_iter()
            .all(|n| parts.next().is_some_and(|s| s.len() == n && code(s)))
        && parts.next().is_none()
        && ["dep-graph.bin", "query-cache.bin", "work-products.bin"]
            .iter()
            .all(|f| entries.contains(&Path::new(f)))
        && entries.iter().all(|p| {
            p.components().count() == 1
                && (matches!(
                    name(p),
                    "dep-graph.bin" | "query-cache.bin" | "work-products.bin" | "metadata.rmeta"
                ) || matches!(
                    p.extension().and_then(|s| s.to_str()),
                    Some("o" | "obj" | "bc")
                ) && p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|v| v.len() == 25 && code(v)))
        })
}

pub(super) fn build(unit: &Path, entries: &[&Path]) -> bool {
    let id = name(unit);
    if !unit.parent().is_some_and(|p| slug(name(p)))
        || id.len() != 16
        || !id.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return false;
    }
    let mut fingerprint = None;
    let mut dependency = None;
    for p in entries {
        if p.components().count() != 2 {
            return false;
        }
        let f = name(p);
        match p.parent().map(name) {
            Some("fingerprint") if f.ends_with(".json") => {
                let stem = f.trim_end_matches(".json");
                if !slug(stem)
                    || !["lib-", "test-", "example-", "bin-", "build-script-"]
                        .iter()
                        .any(|prefix| stem.starts_with(prefix))
                    || fingerprint.replace(stem).is_some()
                {
                    return false;
                }
            }
            Some("out") if f.ends_with(".d") => {
                let stem = f.trim_end_matches(".d");
                if !slug(stem) || dependency.replace(stem).is_some() {
                    return false;
                }
            }
            Some("fingerprint" | "out") => (),
            _ => return false,
        }
    }
    let (Some(fp), Some(dep)) = (fingerprint, dependency) else {
        return false;
    };
    let base = dep.strip_suffix(&format!("-{id}")).unwrap_or(dep);
    if !fp
        .replace('-', "_")
        .ends_with(&format!("_{}", base.replace('-', "_")))
    {
        return false;
    }
    let names = [
        fp.to_owned(),
        format!("{fp}.json"),
        format!("dep-{fp}"),
        format!("output-{fp}"),
        "invoked.timestamp".into(),
    ];
    let mut stamp = false;
    let mut artifact = false;
    let mut pair = false;
    for p in entries {
        let f = name(p);
        if p.starts_with("fingerprint") {
            if !names.iter().any(|n| f == n) {
                return false;
            }
            stamp |= f == "invoked.timestamp";
            pair |= f == fp;
        } else {
            let Some((stem, ext)) = f.rsplit_once('.') else {
                return false;
            };
            if !(stem == dep || stem.strip_prefix("lib") == Some(dep))
                || !matches!(
                    ext,
                    "d" | "rmeta"
                        | "rlib"
                        | "pdb"
                        | "lib"
                        | "exp"
                        | "dll"
                        | "exe"
                        | "o"
                        | "obj"
                        | "a"
                )
            {
                return false;
            }
            artifact |= ext != "d";
        }
    }
    stamp && artifact && pair
}
struct Plan {
    inv: Inventory,
    base_stamp: String,
    single: u64,
    shared: usize,
    aliases: BTreeMap<[u32; 3], u64>,
    estimate: u64,
    logical: u64,
    selected: Vec<(usize, [u32; 3])>,
    retained: usize,
    idle_units: usize,
    busy_units: usize,
}
fn plan(dir: &Path, live: &impl Fn() -> bool, mut space: Option<&mut storage::Index>) -> R<Plan> {
    let (project, profile) = layout(dir).ok_or("缺少 Cargo 标记")?;
    let mut inv = inspect_tree(dir, live, true)?;
    let incremental = name(dir) == "incremental";
    let mut units = BTreeMap::new();
    let mut seal = Sha256::new();
    seal.update(inv.stamp.as_bytes());
    if family(dir) == RUST {
        for path in [
            project.join("Cargo.toml"),
            project.join("Cargo.lock"),
            profile.parent().unwrap().join(".rustc_info.json"),
        ] {
            let h = crate::scan::open(&path, false).map_err(|_| "标记不可读")?;
            for id in identity(&h)? {
                seal.update(id.to_le_bytes())
            }
            seal.update(
                h.metadata()
                    .map_err(|_| "标记已变化")?
                    .last_write_time()
                    .to_le_bytes(),
            );
        }
    }
    // A changed or unsupported lockfile invalidates the entire selection.
    // The local inventory is still useful for per-project capacity trends.
    let candidates = dependencies::candidates(dir, &inv, &mut seal).unwrap_or_default();
    let label = if family(dir) == RUST && ordinary(&project.join("tauri.conf.json")) {
        "Tauri 构建缓存"
    } else if incremental {
        "Rust 增量缓存"
    } else {
        family(dir)
    };
    let mut measured = Vec::new();
    let mut aliases = BTreeMap::new();
    let (mut single, mut shared) = (0, 0);
    for (i, p) in inv.files.iter().enumerate() {
        if i % 256 == 0 && !live() {
            return Err("已暂停".into());
        }
        let h = file(p, false)?;
        let id = identity(&h)?;
        let info = crate::scan::standard(&h).map_err(|_| "文件占用未知")?;
        let allocated = u64::try_from(info.AllocationSize).map_err(|_| "磁盘分配量未知")?;
        for n in id {
            seal.update(n.to_le_bytes())
        }
        seal.update(info.NumberOfLinks.to_le_bytes());
        seal.update(allocated.to_le_bytes());
        let unique = info.NumberOfLinks == 1;
        if let Some(index) = space.as_deref_mut() {
            index.observe(p, label, id, info.EndOfFile as u64, allocated, !unique);
        }
        if unique {
            single += allocated
        } else {
            aliases.insert(id, allocated);
            shared += 1
        }
        measured.push((id, allocated, info.EndOfFile as u64, unique));
        let rel = p.strip_prefix(dir).map_err(|_| "越界")?;
        if family(dir) == RUST && rel.components().count() >= 3 {
            let mut unit = rel;
            while unit.components().count() > 2 {
                unit = unit.parent().unwrap()
            }
            units
                .entry(unit)
                .or_insert_with(Vec::new)
                .push((i, rel.strip_prefix(unit).unwrap()));
        }
    }
    let base_stamp = inv.stamp.clone();
    let (mut idle_units, mut busy_units) = (0, 0);
    let mut selected = vec![];
    let (mut estimate, mut logical) = (0, 0);
    if family(dir) != NODE
        || shared == 0 && !inv.files.iter().any(|p| storage::review_kind(p).is_some())
    {
        for i in candidates {
            let (id, allocation, len, unique) = measured[i];
            if unique {
                selected.push((i, id));
                estimate += allocation;
                logical += len;
            }
        }
    }
    for (unit, files) in units {
        if files
            .iter()
            .any(|(i, rel)| !measured[*i].3 && !(incremental && name(rel) == "metadata.rmeta"))
        {
            continue;
        }
        let entries = files.iter().map(|(_, rel)| *rel).collect::<Vec<_>>();
        let valid = if incremental {
            session(unit, &entries)
        } else {
            build(unit, &entries)
        };
        if !valid {
            continue;
        }
        // A running compiler or test may hold just one unit in this profile.
        // Probe with the same sharing mode used at deletion, without unlinking.
        let available = files.iter().all(|(i, _)| {
            !measured[*i].3
                || file(&inv.files[*i], true).is_ok_and(|handle| {
                    handle
                        .metadata()
                        .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_READONLY == 0)
                })
        });
        if !available {
            busy_units += 1;
            // Bind the omission to the preview. Unlocking a file after
            // confirmation must never enlarge the user's selection.
            seal.update(b"busy-unit");
            seal.update((files[0].0 as u64).to_le_bytes());
            continue;
        }
        idle_units += 1;
        for (i, _) in files {
            let (id, allocation, len, unique) = measured[i];
            if !unique {
                continue;
            }
            selected.push((i, id));
            estimate += allocation;
            logical += len;
        }
    }
    inv.stamp = format!("{:x}", seal.finalize());
    let retained = inv.files.len() - selected.len();
    Ok(Plan {
        inv,
        base_stamp,
        single,
        shared,
        aliases,
        estimate,
        logical,
        selected,
        retained,
        idle_units,
        busy_units,
    })
}

// A rename preserves the relative layout and BOTH halves of the old
// registration. Derive candidates from authorized directories, never use
// the stale pointer as a Git directory or repair the worktree.
fn relocated(repo: &Path, roots: &[PathBuf]) -> R<PathBuf> {
    let bad = "未匹配到唯一的本地 Git 登记";
    let marker = line(&repo.join(".git")).ok_or(bad)?;
    let old = pointer(marker.strip_prefix("gitdir: ").ok_or(bad)?);
    let common = old.parent().and_then(Path::parent).ok_or(bad)?;
    let main = common.parent().ok_or(bad)?;
    let id = name(&old);
    if !old.is_absolute()
        || name(common) != ".git"
        || name(old.parent().unwrap()) != "worktrees"
        || !slug(&id.replace('.', "_"))
        || id.ends_with('.')
        || id.contains("..")
        || old
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(bad.into());
    }
    let mut matched = BTreeSet::new();
    let repo = norm(repo);
    for base in repo
        .ancestors()
        .skip(1)
        .take_while(|a| roots.iter().any(|r| a.starts_with(norm(r))))
    {
        let rel = repo.strip_prefix(base).map_err(|_| bad)?;
        let mut candidates = vec![(base.to_owned(), main.join(rel))];
        if let Some(parent) = main.parent() {
            candidates.push((base.join(name(main)), parent.join(rel)));
        }
        for (root, prior) in candidates {
            let path = root.join(".git/worktrees").join(id);
            if path == old || prior == repo {
                continue;
            }
            let Ok(_pins) = crate::scan::local_directory(&path) else {
                continue;
            };
            if line(&path.join("commondir")).as_deref() == Some("../..")
                && line(&path.join("gitdir")).is_some_and(|v| pointer(&v) == prior.join(".git"))
                && ordinary(&path.join("HEAD"))
                && ordinary(&path.join("index"))
            {
                matched.insert(path);
            }
        }
    }
    if matched.len() != 1 {
        return Err(bad.into());
    }
    if roots.iter().any(|r| main.starts_with(norm(r))) && crate::scan::local_directory(&old).is_ok()
    {
        return Err("旧 Git 登记仍存在".into());
    }
    matched.pop_first().ok_or_else(|| bad.into())
}

#[derive(PartialEq)]
pub(super) struct GitBinding {
    checkout: String,
    snapshot: String,
}

pub(super) fn git_clean(repo: &Path, dir: &Path, roots: &[PathBuf], moved: bool) -> R<GitBinding> {
    let dot = repo.join(".git");
    let admin = if moved {
        relocated(repo, roots)?
    } else {
        registration(repo, roots)?;
        if ordinary(&dot) {
            let marker = line(&dot).ok_or("Git 登记已变化")?;
            pointer(marker.strip_prefix("gitdir: ").ok_or("Git 登记未知")?)
        } else {
            dot
        }
    };
    let _pins = crate::scan::local_directory(&admin).map_err(|_| "Git 登记已变化")?;
    let gitdir = format!("--git-dir={}", display(&admin));
    let tree = format!("--work-tree={}", display(repo));
    let query = |args: &[&str]| {
        let mut cmd = vec![gitdir.as_str(), tree.as_str()];
        cmd.extend_from_slice(args);
        git(repo, &cmd)
    };
    if admin.join("index.lock").try_exists().unwrap_or(true)
        || admin.join("locked").try_exists().unwrap_or(true)
    {
        return Err("Git 工作树已锁定".into());
    }
    if real(Path::new(&query(&["rev-parse", "--show-toplevel"])?))? != repo {
        return Err("Git 根目录已变化".into());
    }
    let rel = dir
        .strip_prefix(repo)
        .map_err(|_| "越界")?
        .to_str()
        .ok_or("路径不可读")?
        .replace('\\', "/");
    let spec = format!(":(icase,literal){rel}");
    if !query(&["ls-files", "-z", "--", &spec])?.is_empty()
        || !query(&[
            "--literal-pathspecs",
            "ls-tree",
            "-r",
            "--name-only",
            "-z",
            "HEAD",
            "--",
            &rel,
        ])?
        .is_empty()
    {
        return Err("Git 已跟踪该目录中的文件".into());
    }
    let index = crate::scan::open(&admin.join("index"), false).map_err(|_| "索引不可读")?;
    // Git replaces its index even on an unrelated refresh. Only the index
    // identity may change on retry, not either half of the registration.
    let admin_id = key(&admin)?;
    let back = line(&admin.join("gitdir"));
    let forward = line(&repo.join(".git"));
    Ok(GitBinding {
        checkout: hash(&json!([admin, admin_id, back, forward, moved])),
        snapshot: hash(&json!([
            admin,
            admin_id,
            identity(&index)?,
            back,
            forward,
            moved
        ])),
    })
}

pub(super) fn preview(
    repo: &Path,
    dir: &Path,
    roots: &[PathBuf],
    moved: bool,
    shared: &mut BTreeMap<[u32; 3], u64>,
    space: &mut storage::Index,
    live: &impl Fn() -> bool,
) -> Option<Value> {
    let _pins = crate::scan::local_directory(dir).ok()?;
    let (project, _) = layout(dir)?;
    let id = key(dir).ok()?;
    let binding = git_clean(repo, dir, roots, moved);
    let why = binding
        .as_ref()
        .err()
        .map(|e| format!("Git 未通过核验 · {e}"));
    let kind = family(dir);
    let label = if kind != RUST {
        kind
    } else if name(dir) == "incremental" {
        "Rust 增量缓存"
    } else {
        "Rust 构建输出"
    };
    let mut row = json!({"kind":kind,"path":display(dir),"repo":display(repo),"head":"","branch":label,"target":"","key":id,
        "pending":false,"eligible":false,"cache":true,"moved":moved,"repoKey":key(repo).ok(),"project":display(project),"reason":why,"token":hash(&json!([dir,id,"blocked"]))});
    let Ok(p) = plan(dir, live, Some(space)) else {
        space.partial = true;
        row["reason"] = json!(why.unwrap_or_else(|| "含链接、文件占用或统计不完整，已保留".into()));
        return Some(row);
    };
    if p.inv.files.is_empty() {
        return None;
    }
    shared.extend(p.aliases);
    let age = p.inv.latest.elapsed().unwrap_or_default().as_secs() / 3600;
    let recent = age < 24;

    let manual_rust = kind == RUST && recent;
    let allowed = why.is_none() && (!recent || manual_rust) && !p.selected.is_empty();
    let reason = why.unwrap_or_else(|| {
        if recent && !manual_rust {
            "最近 24 小时有写入，已保留"
        } else if p.selected.is_empty() {
            "没有符合规则的独占文件"
        } else if manual_rust {
            "最近 24 小时有写入，仅可手动清理闲置单元。下次构建会重新生成"
        } else if kind == NODE {
            "需联网运行 npm ci 恢复，包内本地改动将丢失。仅手动清理"
        } else if kind == GO {
            "仅清理标准分片中的缓存，下次构建会重新生成"
        } else if kind == PYTHON {
            "仅清理有对应 .py 源文件的字节码"
        } else if moved {
            "已核对迁移前的 Git 索引，可直接清理缓存"
        } else {
            "闲置满 24 小时，仅清理验证通过的编译单元"
        }
        .to_owned()
    });
    row["manualOnly"] = json!(manual_rust);
    row["reason"] = json!(reason);
    row["eligible"] = json!(allowed);
    row["token"] = json!(hash(&json!([
        dir,
        id,
        repo,
        row["repoKey"],
        binding.as_ref().ok().map(|b| &b.snapshot),
        p.inv.stamp,
        allowed
    ])));
    if let Ok(b) = &binding {
        row["retryProof"] = json!(hash(&json!([
            dir,
            id,
            repo,
            row["repoKey"],
            b.checkout,
            p.inv.stamp,
            allowed,
            row["token"]
        ])));
    }
    row["facts"] = json!({"bytes":p.inv.bytes,"files":p.inv.files.len(),"types":[],"stamp":p.inv.stamp,
        "firstWrite":p.inv.earliest_file.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs(),"written":p.inv.latest.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs(),"ageHours":age,"singleBytes":p.single,"shared":p.shared,"retained":p.retained,
        "estimate":if allowed {p.estimate}else{0},"selectedBytes":p.logical,"selectedFiles":p.selected.len()});
    if kind == RUST {
        row["facts"]["idleUnits"] = json!(p.idle_units);
        row["facts"]["busyUnits"] = json!(p.busy_units);
    }
    Some(row)
}

// Delete by validated handles only. No recursive removal, and no removal
// of the profile, container directories, unrecognised units or shared files.
pub(super) fn remove(
    state: &Path,
    row: &Value,
    scope: &Path,
    live: &impl Fn() -> bool,
) -> crate::Result<()> {
    let mut retryable = false;
    let first = remove_once(state, row, scope, live, false, &mut retryable);
    if first.is_err() && retryable && manual_task() && live() {
        // Only preflight can request a retry. Never replay a journalled or
        // partially applied deletion, even when its error looks transient.
        return remove_once(state, row, scope, live, true, &mut retryable);
    }
    first
}

fn remove_once(
    state: &Path,
    row: &Value,
    scope: &Path,
    live: &impl Fn() -> bool,
    retry: bool,
    retryable: &mut bool,
) -> crate::Result<()> {
    let raw = Path::new(row["path"].as_str().ok_or("目录失效")?);
    let pins = crate::scan::local_directory(raw)?;
    let dir = real(raw)?;
    let repo = real(Path::new(row["repo"].as_str().ok_or("项目失效")?))?;
    let (root, profile) = layout(&dir).ok_or("缓存结构已变化")?;
    let kind = family(&dir);
    if row["kind"] != kind
        || (kind != RUST && super::kind(&dir, &repo) != Some(kind))
        || !root.starts_with(&repo)
        || row["cache"] != true
        || row["eligible"] != true
        || row["pending"] == true
        || norm(raw) != norm(&dir)
        || !live()
    {
        return Err("清理计划失效".into());
    }
    if !repo.starts_with(real(scope)?) {
        return Err("授权范围已变化".into());
    }
    let roots = &[scope.to_owned()];
    let moved = row["moved"] == true;
    let binding = git_clean(&repo, &dir, roots, moved)?;
    let _mutation = MUTATION.lock().map_err(|_| "保护不可用")?;
    guard(state, &dir)?;
    if load(&db(state)?, "h")?.contains(&row["token"]) {
        return Err("已暂时保留".into());
    }
    // Prevent an intervening nested checkout from changing index ownership.
    for a in dir.ancestors().take_while(|a| *a != repo) {
        if excluded(name(a)) || a.join(".git").try_exists()? {
            return Err("出现嵌套仓库".into());
        }
    }
    if let Err(reason) = resources(state, root, live) {
        *retryable = reason == DOCKER_UNKNOWN;
        return Err(reason.into());
    }
    let mut locks = Vec::new();
    if kind == RUST {
        for lock in [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"] {
            let path = profile.join(lock);
            if path.try_exists()? {
                if !ordinary(&path) {
                    return Err("构建锁状态未知".into());
                }
                locks.push(
                    File::options()
                        .read(true)
                        .share_mode(0)
                        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                        .open(path)
                        .map_err(|_| "Cargo 正在构建")?,
                );
            }
        }
    }
    let planned = plan(&dir, live, None)?;
    let token = hash(&json!([
        dir,
        key(&dir)?,
        repo,
        key(&repo)?,
        binding.snapshot,
        planned.inv.stamp,
        true
    ]));
    if row["token"] != token {
        let proof = hash(&json!([
            dir,
            key(&dir)?,
            repo,
            key(&repo)?,
            binding.checkout,
            planned.inv.stamp,
            true,
            row["token"]
        ]));
        if row["retryProof"] != proof {
            return Err("缓存已变化，请重新扫描".into());
        }
        if !retry {
            *retryable = true;
            return Err("Git 索引已更新，请重新核对".into());
        }
        if load(&db(state)?, "h")?.contains(&json!(token)) {
            return Err("已暂时保留".into());
        }
    }
    if planned.selected.is_empty()
        || (planned.inv.latest.elapsed().unwrap_or_default() < Duration::from_secs(DAY)
            && !(kind == RUST && manual_task()))
    {
        return Err("缓存已变化，请重新扫描".into());
    }
    // Keep source and lock evidence stable while removing the selected files.
    let mut evidence = Vec::new();
    if kind == PYTHON || kind == NODE {
        let paths = if kind == NODE {
            vec![root.join("package.json"), root.join("package-lock.json")]
        } else {
            planned
                .selected
                .iter()
                .map(|(i, _)| {
                    dependencies::python(&dir, &planned.inv.files[*i]).ok_or("源码已变化")
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        for path in paths {
            evidence.push(
                File::options()
                    .read(true)
                    .share_mode(FILE_SHARE_READ)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(path)?,
            );
        }
        if plan(&dir, live, None)?.inv.stamp != planned.inv.stamp {
            return Err("还原条件已变化".into());
        }
    }
    let mut handles = Vec::with_capacity(planned.selected.len());
    let mut parents = BTreeMap::new();
    for &(i, id) in &planned.selected {
        if !live() {
            return Err("已暂停".into());
        }
        let p = &planned.inv.files[i];
        let parent = p.parent().ok_or("没有父目录")?;
        if let std::collections::btree_map::Entry::Vacant(slot) = parents.entry(parent) {
            slot.insert(crate::scan::local_directory(parent)?);
        }
        crate::file_checks::single_stream(p)?;
        let h = file(p, true)?;
        let m = h.metadata()?;
        if identity(&h)? != id
            || crate::scan::links(&h)? != 1
            || m.is_dir()
            || m.modified()? > planned.inv.latest
            || m.file_attributes() & FILE_ATTRIBUTE_READONLY != 0
        {
            return Err("文件已变化或共享".into());
        }
        handles.push(h);
    }
    // Exclusive handles deny writes to the approved set. Re-enumeration
    // catches newly added entries without opening those handles a second time.
    let current = git_clean(&repo, &dir, roots, moved)?;
    if current != binding {
        *retryable = current.checkout == binding.checkout;
        return Err("Git 登记已变化".into());
    }
    if !live() || inspect_tree(&dir, live, true)?.stamp != planned.base_stamp {
        return Err("目录变化或已暂停".into());
    }
    let c = removals(state)?;
    let mut record = json!({"kind":kind,"origin":row["origin"],"path":row["path"],"repo":row["repo"],"branch":"","branchDeleted":false,
        "branchReason":"已核验的开发缓存","pending":true,"bytes":planned.logical,"estimate":planned.estimate,
        "time":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs()});
    record["retried"] = json!(retry);
    // A moved checkout's .git still names the former location. Use only
    // the reciprocal local registration already checked by git_clean.
    let primary = if moved {
        let admin = relocated(&repo, roots)?;
        admin.ancestors().nth(3).ok_or("主仓库未知")?.to_owned()
    } else {
        repo.clone()
    };
    let fence = journal::Fence::begin(state, &primary, &dir, &mut record)?;
    let before = available(&dir);
    // Serialize the short unlink phase with checkout registration. Preserve
    // the pending audit row across a crash, and record partial results too.
    let lease = rusqlite::Transaction::new_unchecked(&c, rusqlite::TransactionBehavior::Immediate)?;
    let result = (|| -> crate::Result<()> {
        crate::coordinator::Ledger::idle_in(&lease, &pins, false)?;
        unlink(handles, live)?;
        if planned
            .selected
            .iter()
            .any(|(i, _)| planned.inv.files[*i].try_exists().unwrap_or(true))
        {
            return Err("未能核实清理结果".into());
        }
        Ok(())
    })();
    if let Err(e) = &result {
        record["reason"] = json!(e.to_string());
    }
    record["pending"] = json!(result.is_err());
    record["freed"] = json!(before.zip(available(&dir)).map(|(a, b)| b - a));
    lease.commit()?;
    if let Err(e) = result {
        fence.interrupted(&record)?;
        return Err(e);
    }
    fence.finish(state, record)?;
    forget(state, row, &token)
}

pub(super) fn unlink(handles: Vec<File>, live: &impl Fn() -> bool) -> crate::Result<()> {
    for h in handles {
        if !live() {
            return Err("清理中断，请核对记录".into());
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
            return Err("删除中断，请核对记录".into());
        }
    }
    Ok(())
}

pub(super) fn forget(state: &Path, row: &Value, token: &str) -> crate::Result<()> {
    // The carrier directory survives. Do not keep advertising the old estimate.
    let mut conn = db(state)?;
    let tx = conn.transaction()?;
    let groups = load(&tx, "workspace")?;
    tx.execute("DELETE FROM tree_review WHERE k LIKE 'workspace%'", [])?;
    for (i, mut group) in groups.into_iter().rev().enumerate() {
        group
            .as_array_mut()
            .ok_or("快照格式未知")?
            .retain(|v| v["token"] != row["token"] && v["token"] != token);
        save(&tx, &format!("workspace{i}"), &group)?;
    }
    tx.commit()?;
    Ok(())
}

#[test]
fn rust_cache_never_follows_a_junction() -> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let repo = tmp.path().join("repo");
    let other = tmp.path().join("other");
    fs::create_dir(&repo)?;
    fs::create_dir_all(other.join("debug/build"))?;
    fs::write(repo.join("Cargo.toml"), "[workspace]")?;
    fs::write(repo.join("Cargo.lock"), "version = 4")?;
    fs::write(other.join(".rustc_info.json"), "{}")?;
    fs::write(other.join("debug/build/unique"), "keep")?;
    crate::file_checks::junction(&repo.join("target"), &other)?;
    assert!(
        preview(
            &repo,
            &repo.join("target/debug/build"),
            &[],
            true,
            &mut BTreeMap::new(),
            &mut storage::Index::default(),
            &|| true
        )
        .is_none()
    );
    assert_eq!(
        fs::read_to_string(other.join("debug/build/unique"))?,
        "keep"
    );
    Ok(())
}
