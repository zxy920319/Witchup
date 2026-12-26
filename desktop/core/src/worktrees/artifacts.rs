//! Manual, file-level history cleanup. A directory is only a display group.
use super::*;
#[path = "msi.rs"]
mod msi;
const KIND: &str = "历史安装包与发布产物";
type Version = [u16; 3];
type Family = (String, String, String);

fn classify(
    file: &str,
    product: &str,
    code: &str,
    platform: &str,
    version: &str,
) -> Option<(Family, Version)> {
    let v: Version = version
        .split('.')
        .map(|s| s.parse().ok())
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let product = product
        .strip_suffix(&format!(" {version}"))
        .unwrap_or(product);
    let expected = format!("{}-{version}-{platform}.msi", product.replace(' ', "-"));
    if product.is_empty()
        || product.len() > 96
        || product.chars().any(char::is_control)
        || !file.eq_ignore_ascii_case(&expected)
        || version != label(v)
        || code.len() != 38
        || !code.bytes().enumerate().all(|(i, b)| match i {
            0 => b == b'{',
            37 => b == b'}',
            9 | 14 | 19 | 24 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
    {
        return None;
    }
    Some((
        (product.into(), code.to_ascii_uppercase(), platform.into()),
        v,
    ))
}
fn label([a, b, c]: Version) -> String {
    format!("{a}.{b}.{c}")
}

fn stage(dir: &Path) -> bool {
    name(dir.parent().unwrap_or(dir)) == "target"
        && ["rc-", "signed-", "release-"]
            .iter()
            .any(|prefix| name(dir).starts_with(prefix))
}
fn root(dir: &Path) -> Option<&Path> {
    if stage(dir) {
        dir.parent()
    } else if matches!(name(dir), "dist" | "release" | "releases" | "out" | "msi") {
        Some(dir)
    } else {
        None
    }
}
fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|s| s.eq_ignore_ascii_case(ext))
}
pub(super) fn observe(roots: &mut BTreeSet<(PathBuf, PathBuf)>, repo: &Path, p: &Path) {
    if has_ext(p, "msi")
        && let Some(base) = p.parent().and_then(root)
        && base != repo
    {
        roots.insert((repo.into(), base.into()));
    }
}

fn open(path: &Path, delete: bool) -> crate::Result<File> {
    let f = File::options()
        .access_mode(FILE_GENERIC_READ | if delete { DELETE } else { 0 })
        .share_mode(if delete { 0 } else { FILE_SHARE_READ })
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_READONLY) != 0
        || m.len() == 0
    {
        return Err("发布文件类型已变化".into());
    }
    unique_id(&f)?;
    crate::file_checks::single_stream(path)?;
    Ok(f)
}

#[derive(Serialize, PartialEq)]
struct Stamp {
    id: [u32; 3],
    len: u64,
    allocated: u64,
    modified: u64,
    digest: String,
}
fn stamp(mut f: &File) -> crate::Result<Stamp> {
    let m = f.metadata()?;
    let mut sha = Sha256::new();
    std::io::copy(&mut f, &mut sha)?;
    Ok(Stamp {
        id: unique_id(f)?,
        len: m.len(),
        allocated: crate::scan::standard(f)?.AllocationSize.try_into()?,
        modified: m.last_write_time(),
        digest: format!("{:x}", sha.finalize()),
    })
}

struct Release {
    path: PathBuf,
    package: msi::Package,
    stamp: Stamp,
    single: bool,
}

fn entries(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    fs::read_dir(dir)?.map(|e| e.map(|e| e.path())).collect()
}
fn packages(repo: &Path, base: &Path, live: &impl Fn() -> bool) -> crate::Result<Vec<Release>> {
    let _base = crate::scan::local_directory(base)?;
    let dirs = if name(base) == "target" {
        entries(base)?.into_iter().filter(|d| stage(d)).collect()
    } else {
        vec![base.to_owned()]
    };
    let mut releases = vec![];
    for dir in dirs {
        let Ok(_pins) = crate::scan::local_directory(&dir) else {
            continue;
        };
        if dir
            .ancestors()
            .take_while(|d| *d != repo)
            .any(|d| excluded(name(d)) || d.join(".git").try_exists().unwrap_or(true))
        {
            continue;
        }
        let Ok(files) = entries(&dir) else { continue };
        let files = files
            .into_iter()
            .filter(|p| has_ext(p, "msi"))
            .collect::<Vec<_>>();
        let single = files.len() == 1;
        for path in files {
            if !live() {
                return Err("已暂停".into());
            }
            let Ok(file) = open(&path, false) else {
                continue;
            };
            if let Some(package) = msi::Package::read(&path)
                && let Ok(stamp) = stamp(&file)
            {
                releases.push(Release {
                    path,
                    package,
                    stamp,
                    single,
                });
            }
        }
    }
    Ok(releases)
}

type List = BTreeMap<PathBuf, Stamp>;
struct Plan {
    row: Value,
    remove: List,
    keep: List,
}

fn plan(
    repo: &Path,
    dir: &Path,
    old: &[&Release],
    keep: &[&Release],
    reason: &str,
) -> crate::Result<Plan> {
    let _pins = crate::scan::local_directory(dir)?;
    let mut remove = List::new();
    let mut retained = List::new();
    for (group, list) in [(old, &mut remove), (keep, &mut retained)] {
        for r in group {
            let _pins = crate::scan::local_directory(r.path.parent().ok_or("目录失效")?)?;
            let s = stamp(&open(&r.path, false)?)?;
            if s != r.stamp {
                return Err("版本文件已变化".into());
            }
            list.insert(r.path.clone(), s);
        }
    }
    if stage(dir) && old[0].single {
        for p in entries(dir)?.into_iter().filter(|p| has_ext(p, "exe")) {
            if let Ok(f) = open(&p, false)
                && old[0].package.companion(&p, f.metadata()?.len()).is_some()
            {
                remove.insert(p, stamp(&f)?);
            }
        }
    }
    let names = remove.keys().map(|p| name(p)).collect::<Vec<_>>();
    if names.iter().map(|n| n.len()).sum::<usize>() > 4096 {
        return Err("清单过长".into());
    }
    let bytes = remove.values().map(|s| s.len).sum::<u64>();
    let estimate = remove.values().map(|s| s.allocated).sum::<u64>();
    let id = key(dir)?;
    let token = hash(&json!([KIND, key(repo)?, id, remove, retained]));
    let row = json!({"kind":KIND,"artifact":true,"manualOnly":true,"path":display(dir),"repo":display(repo),
        "branch":name(dir),"head":"","target":"","eligible":true,"pending":false,"key":id,"token":token,
        "releaseFiles":names,"reason":reason,
        "facts":{"files":names.len(),"selectedFiles":names.len(),"bytes":bytes,"estimate":estimate,"types":[]}});
    Ok(Plan {
        row,
        remove,
        keep: retained,
    })
}

fn latest(versions: impl Iterator<Item = Version>) -> Vec<Version> {
    versions
        .collect::<BTreeSet<_>>()
        .into_iter()
        .rev()
        .take(2)
        .collect()
}

fn plans(
    repo: &Path,
    base: &Path,
    roots: &[PathBuf],
    focus: Option<&Path>,
    summary: &mut Vec<String>,
    live: &impl Fn() -> bool,
) -> crate::Result<Vec<Plan>> {
    let packages = packages(repo, base, live)?;
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for r in &packages {
        groups.entry(&r.package.family).or_default().push(r);
    }
    let mut plans = vec![];
    for ((product, _, arch), group) in groups {
        let versions = latest(group.iter().map(|r| r.package.version));
        let reason = format!(
            "{product} · {arch} · 保留最新 {}{}",
            label(versions[0]),
            versions
                .get(1)
                .map(|v| format!("、回退 {}", label(*v)))
                .unwrap_or_default()
        );
        if summary.len() < 64 {
            summary.push(format!("{} · {reason}", display(base)));
        }
        let (keep, old): (Vec<_>, Vec<_>) = group
            .into_iter()
            .partition(|r| versions.contains(&r.package.version));
        let mut dirs = BTreeMap::<_, Vec<_>>::new();
        for r in old {
            let dir = r.path.parent().ok_or("目录失效")?;
            if focus.is_none_or(|d| d == dir) {
                dirs.entry(dir).or_default().push(r);
            }
        }
        for (dir, old) in dirs {
            if roots.iter().any(|r| norm(r).starts_with(norm(dir))) || !live() {
                continue;
            }
            if rust_cache::git_clean(repo, dir, roots, false).is_ok()
                && let Ok(p) = plan(repo, dir, &old, &keep, &reason)
            {
                plans.push(p);
            }
        }
    }
    Ok(plans)
}

pub(super) fn preview(
    repo: &Path,
    base: &Path,
    roots: &[PathBuf],
    summary: &mut Vec<String>,
    live: &impl Fn() -> bool,
) -> crate::Result<Vec<Value>> {
    Ok(plans(repo, base, roots, None, summary, live)?
        .into_iter()
        .map(|p| p.row)
        .collect())
}

pub(super) fn remove(
    state: &Path,
    row: &Value,
    scope: &Path,
    live: &impl Fn() -> bool,
) -> crate::Result<()> {
    if !manual_task() || row["kind"] != KIND {
        return Err("历史产物仅支持手动确认".into());
    }
    let dir = checked_dir(Path::new(row["path"].as_str().ok_or("目录失效")?))?;
    let repo = checked_dir(Path::new(row["repo"].as_str().ok_or("项目失效")?))?;
    let base = root(&dir).ok_or("发布目录失效")?;
    if !repo.starts_with(checked_dir(scope)?) || !base.starts_with(&repo) || base == repo {
        return Err("授权范围已变化".into());
    }
    let pins = crate::scan::local_directory(&dir)?;
    let roots = &[scope.to_owned()];
    let binding = rust_cache::git_clean(&repo, &dir, roots, false)?;
    resources(state, &dir, live)?;
    let _mutation = MUTATION.lock().map_err(|_| "保护不可用")?;
    guard(state, &dir)?;
    if load(&db(state)?, "h")?.contains(&row["token"]) {
        return Err("已暂时保留".into());
    }
    // Rebuild using filesystem enumeration, never join names from the renderer.
    let plan = plans(&repo, base, roots, Some(&dir), &mut vec![], live)?
        .into_iter()
        .find(|p| p.row["token"] == row["token"] && p.row["releaseFiles"] == row["releaseFiles"])
        .ok_or("清单或留存版本已变化，请复扫")?;
    let mut retained = vec![];
    let mut handles = vec![];
    for (p, s) in &plan.keep {
        let pin = crate::scan::local_directory(p.parent().ok_or("留存位置失效")?)?;
        let f = open(p, false)?;
        if stamp(&f)? != *s {
            return Err("留存文件已变化".into());
        }
        retained.push((pin, f));
    }
    for (p, s) in &plan.remove {
        let f = open(p, true)?;
        if stamp(&f)? != *s {
            return Err("清单文件已变化".into());
        }
        handles.push(f);
    }
    if !live() || rust_cache::git_clean(&repo, &dir, roots, false)? != binding {
        return Err("登记变化或已暂停".into());
    }
    let row = &plan.row;
    let c = removals(state)?;
    let mut record = json!({"kind":KIND,"path":row["path"],"repo":row["repo"],"branch":"","branchDeleted":false,
        "branchReason":row["reason"],"releaseFiles":row["releaseFiles"],"pending":true,
        "bytes":row["facts"]["bytes"],"estimate":row["facts"]["estimate"],
        "time":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs()});
    let fence = journal::Fence::begin(state, &repo, &dir, &mut record)?;
    let lease = rusqlite::Transaction::new_unchecked(&c, rusqlite::TransactionBehavior::Immediate)?;
    let result = (|| -> crate::Result<()> {
        crate::coordinator::Ledger::idle_in(&lease, &pins, false)?;
        rust_cache::unlink(handles, live)?;
        for p in plan.remove.keys() {
            if p.try_exists()? {
                return Err("仍有清单文件".into());
            }
        }
        for (p, s) in &plan.keep {
            if key(p)? != s.id {
                return Err("留存文件复核失败".into());
            }
        }
        Ok(())
    })();
    lease.commit()?;
    if let Err(e) = result {
        record["reason"] = json!(e.to_string());
        fence.interrupted(&record)?;
        return Err(e);
    }
    record["retainedVerified"] = json!(retained.len());
    fence.finish(state, record)?;
    rust_cache::forget(state, row, row["token"].as_str().ok_or("凭据无效")?)
}

#[test]
fn same_product_and_platform_only() {
    let code = "{11111111-2222-3333-4444-555555555555}";
    let parse = |file, product, arch, version| classify(file, product, code, arch, version);
    let a = parse("Demo-1.0.9-x64.msi", "Demo 1.0.9", "x64", "1.0.9").unwrap();
    let b = parse("Demo-1.0.10-x64.msi", "Demo", "x64", "1.0.10").unwrap();
    assert_eq!(a.0, b.0);
    assert_ne!(
        a.0,
        parse("Demo-1.0.9-arm64.msi", "Demo", "arm64", "1.0.9")
            .unwrap()
            .0
    );
    assert!(parse("Demo-1.0.9-x64.msi", "Other", "x64", "1.0.9").is_none());
    assert!(parse("Demo-1.0.9-x64.msi", "Demo", "x86", "1.0.9").is_none());
    assert!(parse("Demo-1.0.9-x64.msi", "Demo", "x64", "1.0.10").is_none());
    assert!(parse("Demo-1.0.9-x64.msi", "Demo", "x64", "1.0.9-beta").is_none());
    assert_eq!(
        latest([a.1, b.1, [1, 0, 11], [1, 0, 11]].into_iter()),
        [[1, 0, 11], [1, 0, 10]]
    );
}

#[test]
fn artifacts_require_current_manual_manifest_and_preserve_unlisted_files() -> crate::Result<()> {
    let temp = tempfile::tempdir()?;
    let repo = temp.path().join("repo");
    let state = temp.path().join("state");
    fs::create_dir(&state)?;
    fs::create_dir(&repo)?;
    git(&repo, &["init", "-b", "main"])?;
    git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "init",
        ],
    )?;
    let repo = real(&repo)?;
    let dir = repo.join("releases");
    fs::create_dir(&dir)?;
    let pkg = |v: &str| dir.join(format!("Demo-{v}-x64.msi"));
    for v in ["1.0.9", "1.0.10", "1.0.11"] {
        msi::fixture(&pkg(v), v);
    }
    fs::write(pkg("9.0.0"), "not a package")?;
    fs::write(dir.join("notes.txt"), "independent")?;
    let roots = std::slice::from_ref(&repo);
    let scan = || -> crate::Result<Value> {
        super::scan(&state, roots, true, || true)?;
        Ok(panel(&state)?["items"][0].clone())
    };
    let row = scan()?;
    assert_eq!(row["releaseFiles"], json!(["Demo-1.0.9-x64.msi"]));
    let clean = |r: &Value| cleanup_task(true, || selected_scoped(&state, r, &repo, &|| true));
    assert!(selected_scoped(&state, &row, &repo, &|| true).is_err());
    let mut edited = row.clone();
    edited["releaseFiles"] = json!(["notes.txt"]);
    assert!(clean(&edited).is_err());
    fs::remove_file(pkg("1.0.10"))?;
    assert!(clean(&row).is_err());
    assert!(pkg("1.0.9").exists());
    msi::fixture(&pkg("1.0.10"), "1.0.10");
    let row = scan()?;
    fs::remove_file(pkg("1.0.9"))?;
    msi::fixture(&pkg("1.0.9"), "1.0.9");
    assert!(clean(&row).is_err());
    clean(&scan()?)?;
    assert!(!pkg("1.0.9").exists());
    assert!(pkg("1.0.10").exists() && pkg("1.0.11").exists() && pkg("9.0.0").exists());
    assert_eq!(fs::read(dir.join("notes.txt"))?, b"independent");
    assert!(scan()?.is_null());
    Ok(())
}
