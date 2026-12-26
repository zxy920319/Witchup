//! Evidence for selective, local cache plans. Never run package managers.
use super::*;

pub(super) fn family(dir: &Path) -> &'static str {
    match name(dir) {
        "__pycache__" => PYTHON,
        "node_modules" => NODE,
        "go-build" | "go-review-cache" => GO,
        _ => RUST,
    }
}
fn read(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    crate::scan::open(path, false)
        .ok()?
        .take(16_777_217)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= 16_777_216).then_some(bytes)
}
pub(super) fn python(dir: &Path, file: &Path) -> Option<PathBuf> {
    if file.parent() != Some(dir) {
        return None;
    }
    let stem = name(file).strip_suffix(".pyc")?;
    let stem = stem
        .strip_suffix(".opt-1")
        .or_else(|| stem.strip_suffix(".opt-2"))
        .unwrap_or(stem);
    let (module, version) = stem.rsplit_once(".cpython-")?;
    if !slug(module)
        || !(2..=3).contains(&version.len())
        || !version.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let source = dir.parent()?.join(format!("{module}.py"));
    ordinary(&source).then_some(source)
}
fn go(dir: &Path, file: &Path) -> bool {
    let Some(shard) = file.parent() else {
        return false;
    };
    let f = name(file);
    let Some(id) = f.strip_suffix("-a").or_else(|| f.strip_suffix("-d")) else {
        return false;
    };
    shard.parent() == Some(dir)
        && id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && name(shard) == &id[..2]
}

// Restrict npm to a reproducible installation. Reject local/workspace links,
// stray top-level folders, missing manifests and changed dependency specs.
fn npm(dir: &Path, inv: &Inventory, seal: &mut Sha256) -> Option<()> {
    let root = dir.parent()?;
    let mut json_file = |p: PathBuf| -> Option<Value> {
        let bytes = read(&p)?;
        seal.update(Sha256::digest(&bytes));
        serde_json::from_slice(&bytes).ok()
    };
    let manifest = json_file(root.join("package.json"))?;
    let lock = json_file(root.join("package-lock.json"))?;
    let installed = json_file(dir.join(".package-lock.json"))?;
    let packages = installed["packages"].as_object()?;
    let locked = lock["packages"].as_object()?;
    if packages.is_empty()
        || !manifest.is_object()
        || !locked.get("")?.is_object()
        || !matches!(lock["lockfileVersion"].as_u64(), Some(2 | 3))
    {
        return None;
    }
    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        if manifest[field] != locked[""][field] {
            return None;
        }
    }
    let mut seen = BTreeSet::new();
    for file in &inv.files {
        let rel = file.strip_prefix(root).ok()?;
        if rel == Path::new("node_modules/.package-lock.json") {
            continue;
        }
        let n = name(file).to_ascii_lowercase();
        if n.starts_with(".env")
            || matches!(n.as_str(), ".npmrc" | "id_rsa" | ".git" | "credentials")
            || n.ends_with(".pem")
            || n.ends_with(".key")
        {
            return None;
        }
        if rel.starts_with("node_modules/.bin") && rel.components().count() == 3 {
            continue;
        }
        let pkg = rel.ancestors().skip(1).find(|a| {
            a.parent().is_some_and(|p| {
                name(p) == "node_modules"
                    || (name(p).starts_with('@')
                        && p.parent().is_some_and(|g| name(g) == "node_modules"))
            }) && !name(a).starts_with('@')
        })?;
        if !seen.insert(pkg) {
            continue;
        }
        let key = pkg.to_str()?.replace('\\', "/");
        let entry = packages.get(&key)?;
        let spec = locked.get(&key)?;
        if entry["link"] == true
            || !entry["integrity"].as_str()?.starts_with("sha")
            || entry["integrity"] != spec["integrity"]
            || entry["version"] != spec["version"]
            || !spec["resolved"].as_str()?.starts_with("https://")
            || entry["version"].as_str()?
                != json_file(root.join(pkg).join("package.json"))?["version"].as_str()?
        {
            return None;
        }
    }
    (!seen.is_empty()).then_some(())
}

pub(super) fn candidates(dir: &Path, inv: &Inventory, seal: &mut Sha256) -> R<Vec<usize>> {
    let mut selected = vec![];
    match family(dir) {
        NODE => {
            npm(dir, inv, seal).ok_or("仅支持有匹配锁文件的 npm 安装")?;
            selected.extend(0..inv.files.len());
        }
        GO => {
            let readme = read(&dir.join("README")).ok_or("没有 Go 缓存标记")?;
            if !String::from_utf8_lossy(&readme)
                .contains("cached build artifacts from the Go build system")
            {
                return Err("Go 缓存标记不匹配".into());
            }
            seal.update(readme);
            for (i, p) in inv.files.iter().enumerate() {
                if go(dir, p) {
                    selected.push(i)
                }
            }
        }
        PYTHON => {
            for (i, p) in inv.files.iter().enumerate() {
                if let Some(source) = python(dir, p) {
                    seal.update((i as u64).to_le_bytes());
                    for n in key(&source)? {
                        seal.update(n.to_le_bytes());
                    }
                    selected.push(i);
                }
            }
        }
        _ => {}
    }
    Ok(selected)
}
