//! Explicit, local-only AppData maintenance.
use super::*;
#[path = "appdata_db.rs"]
mod compact;
#[path = "appdata_tools.rs"]
mod tools;
pub(super) fn tool_alerts(state: &Path, live: &impl Fn() -> bool) -> crate::Result<Vec<String>> {
    tools::alerts(state, live)
}
#[path = "appdata_updates.rs"]
mod updates;
pub fn configure_tool(state: &Path, values: &[String]) -> crate::Result<()> {
    root(state)?;
    tools::configure(state, values)
}

use crate::names;
use std::io::{Read, Seek};

#[derive(Clone, Copy, PartialEq)]
enum Type {
    Cargo,
    Version,
    Model,
    Database,
    Tool(usize),
    Update,
}
struct Target {
    kind: Type,
    path: PathBuf,
}
impl Target {
    fn label(&self) -> &'static str {
        match self.kind {
            Type::Cargo => "临时 Rust 编译产物",
            Type::Version => "历史应用版本",
            Type::Model => "临时浏览器重复模型",
            Type::Database => "盘点库空闲页",
            Type::Tool(i) => tools::TOOLS[i].0,
            Type::Update => "已完成的升级包",
        }
    }
    fn id(&self) -> String {
        hash(&json!([self.label(), self.path]))
    }
}
fn children(dir: &Path) -> Vec<PathBuf> {
    let Ok(_pins) = crate::scan::local_directory(dir) else {
        return vec![];
    };
    let mut list = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (e.file_type().ok()?.is_dir()
                && !name(&p).is_empty()
                && crate::scan::local_directory(&p).is_ok())
            .then_some(p)
        })
        .collect::<Vec<_>>();
    list.sort();
    list
}
fn targets(local: &Path) -> Vec<Target> {
    let mut out = vec![];
    let mut add = |kind, path: PathBuf| {
        if path.exists() {
            out.push(Target { kind, path });
        }
    };
    for profile in [
        names::PREVIEW_ID,
        names::LEGACY_PREVIEW_ID,
        names::WORKTREE042_ID,
        names::LEGACY_WORKTREE042_ID,
        names::LOCALRC_ID,
        names::LEGACY_LOCALRC_ID,
    ] {
        add(Type::Database, local.join(profile).join("inventory.db"));
    }
    for dir in children(&local.join("WuMode-Handoff")) {
        add(Type::Cargo, dir.join("desktop/target/debug"));
    }
    for dir in children(&local.join("Temp")) {
        let n = name(&dir).to_ascii_lowercase();
        if n.starts_with("chrome-") {
            for version in children(&dir.join("OptGuideOnDeviceModel")) {
                if name(&version).split('.').count() == 4
                    && name(&version).split('.').all(|n| n.parse::<u32>().is_ok())
                {
                    add(Type::Model, version.join("weights.bin"));
                }
            }
        }
        if n.starts_with("wumode-") || n.starts_with("witchup-") || n.starts_with("agent-") {
            for project in std::iter::once(dir.clone()).chain(children(&dir)) {
                add(Type::Cargo, project.join("target/debug"));
            }
        }
    }
    for dir in children(&local.join("Programs/AI-Collaboration-Board/versions")) {
        if !name(&dir).starts_with('.') {
            add(Type::Version, dir);
        }
    }
    for dir in children(local) {
        if name(&dir).ends_with("-updater") && dir.join("pending/update-info.json").is_file() {
            add(Type::Update, dir.join("pending"));
        }
    }
    for (i, (_, dir, _)) in tools::TOOLS.iter().enumerate() {
        add(Type::Tool(i), local.join(dir));
    }
    out
}

#[derive(Default)]
struct Plan {
    pins: Vec<File>,
    files: Vec<PathBuf>,
    handles: Vec<File>,
    dirs: Vec<(PathBuf, [u32; 3])>,
    bytes: u64,
    detail: String,
    evidence: Value,
    budget: Value,
    digest: Sha256,
}
fn checksum(mut f: &File) -> crate::Result<String> {
    f.rewind()?;
    let mut sha = Sha256::new();
    std::io::copy(&mut f, &mut sha)?;
    Ok(format!("{:x}", sha.finalize()))
}
fn read_bytes(mut f: &File, limit: u64) -> crate::Result<Vec<u8>> {
    f.rewind()?;
    if f.metadata()?.len() > limit {
        return Err("清单过大".into());
    }
    let mut buf = vec![];
    f.read_to_end(&mut buf)?;
    Ok(buf)
}
impl Plan {
    fn pin(&mut self, p: &Path) -> crate::Result<()> {
        self.pins.extend(crate::scan::local_directory(p)?);
        self.digest.update(serde_json::to_vec(&key(p)?)?);
        Ok(())
    }
    fn retain(&mut self, p: &Path) -> crate::Result<&File> {
        self.pin(p.parent().ok_or("目录失效")?)?;
        let f = crate::scan::open(p, false)?;
        unique_id(&f)?;
        self.pins.push(f);
        Ok(self.pins.last().unwrap())
    }
    fn bind(&mut self, p: &Path, commit: bool, package: bool) -> crate::Result<[u32; 3]> {
        self.bind_file(p, commit, package, false)
    }
    fn bind_file(
        &mut self,
        p: &Path,
        commit: bool,
        package: bool,
        exclusive: bool,
    ) -> crate::Result<[u32; 3]> {
        let f = File::options()
            .access_mode(FILE_GENERIC_READ | if commit { DELETE } else { 0 })
            .share_mode(if exclusive {
                0
            } else if commit {
                FILE_SHARE_DELETE | FILE_SHARE_READ
            } else {
                FILE_SHARE_READ
            })
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(p)?;
        let m = f.metadata()?;
        if !m.is_file()
            || m.file_attributes()
                & (FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE)
                != 0
        {
            return Err("文件已变化或只读".into());
        }
        crate::file_checks::check_streams(p, package)?;
        let id = identity(&f)?;
        let info = crate::scan::standard(&f)?;
        self.digest.update(serde_json::to_vec(&(
            p,
            id,
            m.len(),
            m.last_write_time(),
            info.NumberOfLinks,
            info.AllocationSize,
        ))?);
        self.files.push(p.into());
        self.handles.push(f);
        Ok(id)
    }
    fn account(&mut self) -> crate::Result<()> {
        let mut ids = BTreeMap::new();
        for f in &self.handles {
            let info = crate::scan::standard(f)?;
            let entry =
                ids.entry(identity(f)?)
                    .or_insert((0, info.NumberOfLinks, info.AllocationSize));
            entry.0 += 1;
        }
        for (count, links, allocated) in ids.into_values() {
            if count != links {
                return Err("存在范围外的硬链接".into());
            }
            self.bytes += u64::try_from(allocated)?;
        }
        Ok(())
    }
    fn row(&self, t: &Target) -> Value {
        let token = format!(
            "{}{:x}",
            t.id(),
            self.digest
                .clone()
                .chain_update(self.evidence.to_string())
                .finalize()
        );
        json!({"kind":t.label(),"path":display(&t.path),"detail":self.detail,"estimate":self.bytes,
               "files":self.files.len(),"compact":t.kind==Type::Database,"token":token})
    }
}

fn model(plan: &mut Plan, local: &Path, p: &Path, commit: bool) -> crate::Result<()> {
    let version = p.parent().ok_or("版本目录未知")?;
    let profile = version.ancestors().nth(2).ok_or("临时目录未知")?;
    for marker in ["SingletonLock", "lockfile", "Default/LOCK"] {
        let path = profile.join(marker);
        if path.try_exists()? {
            plan.pins.push(
                File::options()
                    .read(true)
                    .share_mode(0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(path)?,
            );
        }
    }
    let official = local
        .join("Google/Chrome/User Data/OptGuideOnDeviceModel")
        .join(name(version))
        .join("weights.bin");
    let keep = plan.retain(&official)?;
    let id = unique_id(keep)?;
    if keep.metadata()?.len() == 0 || keep.metadata()?.len() != p.metadata()?.len() {
        return Err("模型尺寸不匹配".into());
    }
    let digest = checksum(keep)?;
    if plan.bind(p, commit, false)? == id || checksum(&plan.handles[0])? != digest {
        return Err("模型内容不匹配".into());
    }
    plan.evidence = json!([official, id, digest]);
    plan.detail = format!("仅移除临时副本，保留 {}", display(&official));
    Ok(())
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    platform: String,
    arch: String,
    files: Vec<Member>,
}
#[derive(Deserialize)]
struct Member {
    path: String,
    bytes: u64,
    sha256: String,
}
fn version(
    plan: &mut Plan,
    dir: &Path,
    commit: bool,
    live: &impl Fn() -> bool,
) -> crate::Result<()> {
    let versions = dir.parent().ok_or("应用目录失效")?;
    let root = versions.parent().ok_or("应用目录失效")?;
    if commit {
        plan.pins.push(
            File::options()
                .read(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(root.join(".package-lock"))?,
        );
    }
    let mut keep = vec![];
    for marker in ["current.json", "previous.json"] {
        let b = read_bytes(plan.retain(&root.join(marker))?, 4096)?;
        let data: Value = serde_json::from_slice(&b)?;
        let v = data["version"].as_str().ok_or("缺少版本指针")?;
        if v.is_empty()
            || v.starts_with('.')
            || !v
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.'))
        {
            return Err("版本指针异常".into());
        }
        if name(dir).eq_ignore_ascii_case(v) {
            return Ok(());
        }
        plan.retain(&versions.join(v).join("package-manifest.json"))?;
        keep.push(v.to_owned());
    }
    let mf = dir.join("package-manifest.json");
    plan.bind(&mf, commit, true)?;
    let bytes = read_bytes(&plan.handles[0], 32 * 1024 * 1024)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    let sha = format!("{:x}", Sha256::digest(&bytes));
    if manifest.platform != "win32"
        || manifest.arch != "x64"
        || manifest.files.is_empty()
        || name(dir) != format!("{}-{}", manifest.version, &sha[..12])
    {
        return Err("安装清单身份不匹配".into());
    }
    let mut expected = BTreeMap::new();
    for entry in manifest.files {
        if expected
            .insert(entry.path.replace('\\', "/"), entry)
            .is_some()
        {
            return Err("安装清单重复".into());
        }
    }
    let inv = inventory(dir, live)?;
    for folder in &inv.dirs {
        plan.pins.push(crate::scan::open(folder, true)?);
    }
    for p in &inv.files {
        if p == &mf {
            continue;
        }
        if !live() {
            return Err("已暂停".into());
        }
        let rel = p
            .strip_prefix(dir)?
            .to_str()
            .ok_or("路径无效")?
            .replace('\\', "/");
        let entry = expected.remove(&rel).ok_or("发现安装清单外的文件")?;
        plan.bind(p, commit, true)?;
        let f = plan.handles.last().unwrap();
        if f.metadata()?.len() != entry.bytes || !checksum(f)?.eq_ignore_ascii_case(&entry.sha256) {
            return Err("安装文件已修改".into());
        }
    }
    if !expected.is_empty() {
        return Err("安装不完整".into());
    }
    plan.dirs = inv
        .dirs
        .into_iter()
        .map(|p| {
            let id = inv.ids[&p];
            (p, id)
        })
        .collect();
    plan.detail = format!("保留当前 {} 和回退 {}", keep[0], keep[1]);
    plan.evidence = json!([keep, sha]);
    Ok(())
}

// Reuse Cargo unit proofs. A top-level debug binary or PDB is eligible only
// when it is another hard link to a verified output in this very profile.
fn cargo_plan(
    plan: &mut Plan,
    dir: &Path,
    commit: bool,
    live: &impl Fn() -> bool,
) -> crate::Result<()> {
    let repo = dir.ancestors().nth(2).ok_or("项目失效")?;
    let roots = [repo.to_owned()];
    let binding = rust_cache::git_clean(repo, dir, &roots, false)?;
    for marker in ["Cargo.toml", "Cargo.lock", "target/.rustc_info.json"] {
        plan.retain(&repo.join(marker))?;
    }
    for lock in [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"] {
        let p = dir.join(lock);
        if p.try_exists()? {
            plan.pins.push(
                File::options()
                    .read(true)
                    .share_mode(0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(p)?,
            );
        }
    }
    let inv = inspect_tree(dir, live, true)?;
    let mut groups = BTreeMap::<PathBuf, Vec<(&Path, &Path)>>::new();
    for p in &inv.files {
        let mut rel = p.strip_prefix(dir)?;
        if rel.components().count() < 4 {
            continue;
        }
        let incremental = rel.starts_with("incremental");
        if !incremental && !rel.starts_with("build") {
            continue;
        }
        while rel.components().count() > 3 {
            rel = rel.parent().ok_or("单元失效")?;
        }
        let sub = p.strip_prefix(dir)?.strip_prefix(rel)?;
        groups.entry(rel.to_owned()).or_default().push((p, sub));
    }
    let mut verified = BTreeSet::new();
    for (unit, files) in groups {
        let entries = files.iter().map(|(_, sub)| *sub).collect::<Vec<_>>();
        let ok = if unit.starts_with("build") {
            // MSVC writes paired import libraries and exports next to proc-macro DLLs.
            let peers = entries
                .iter()
                .map(|p| {
                    if matches!(p.extension().and_then(|e| e.to_str()), Some("lib" | "exp"))
                        && let Some(base) = p
                            .to_str()
                            .and_then(|s| s.strip_suffix(".lib").or_else(|| s.strip_suffix(".exp")))
                        && base.ends_with(".dll")
                        && entries.contains(&Path::new(base))
                    {
                        return Path::new(base);
                    }
                    *p
                })
                .collect::<Vec<_>>();
            rust_cache::build(&unit, &peers)
        } else {
            rust_cache::session(&unit, &entries)
        };
        if ok {
            verified.extend(files.into_iter().map(|(p, _)| p.to_owned()));
        }
    }
    let mut ids = BTreeMap::<_, Vec<_>>::new();
    for p in &verified {
        ids.entry(key(p)?).or_default().push(p.clone());
    }
    let examples = dir.join("examples");
    for p in inv
        .files
        .iter()
        .filter(|p| p.parent() == Some(dir) || p.parent() == Some(&examples))
    {
        if matches!(
            p.extension().and_then(|e| e.to_str()),
            Some("exe" | "rlib" | "pdb" | "dll")
        ) && let Some(paths) = ids.get_mut(&key(p)?)
        {
            paths.push(p.clone());
        }
    }
    for folder in &inv.dirs {
        plan.pins.push(crate::scan::open(folder, true)?);
    }
    for (id, paths) in ids {
        if !live() {
            return Err("已暂停".into());
        }
        if crate::scan::links(&file(&paths[0], false)?)? as usize != paths.len() {
            continue;
        }
        for p in paths {
            if plan.bind(&p, commit, false)? != id {
                return Err("构建输出已变化".into());
            }
        }
    }
    if commit && rust_cache::git_clean(repo, dir, &roots, false)? != binding {
        return Err("项目登记已变化".into());
    }
    plan.detail = "仅清理已核验的 Cargo 编译单元及其同目录硬链接，保留源码与交接资料".into();
    Ok(())
}

#[cfg(test)]
fn prepare(
    local: &Path,
    t: &Target,
    commit: bool,
    live: &impl Fn() -> bool,
) -> crate::Result<Plan> {
    prepare_in(local, local, t, commit, live)
}

fn prepare_in(
    state: &Path,
    local: &Path,
    t: &Target,
    commit: bool,
    live: &impl Fn() -> bool,
) -> crate::Result<Plan> {
    let mut plan = Plan::default();
    let dir = if matches!(t.kind, Type::Database | Type::Model) {
        t.path.parent().ok_or("目录失效")?
    } else {
        &t.path
    };
    plan.pin(dir)?;
    match t.kind {
        Type::Update => updates::collect(&mut plan, local, &t.path, commit)?,
        Type::Tool(i) => tools::collect(&mut plan, t, i, tools::policy(state, i)?, commit, live)?,
        Type::Database => {
            (plan.bytes, plan.evidence) = compact::estimate(&t.path)?;
            plan.detail = "只整理空闲页，核对历史快照与文件定位。整理期间暂时锁定此库".into();
        }
        Type::Model => model(&mut plan, local, &t.path, commit)?,
        Type::Version => version(&mut plan, &t.path, commit, live)?,
        Type::Cargo => cargo_plan(&mut plan, &t.path, commit, live)?,
    }
    plan.account()?;
    Ok(plan)
}

fn root(state: &Path) -> crate::Result<PathBuf> {
    let local = checked_dir(Path::new(
        &env::var_os("LOCALAPPDATA").ok_or("找不到本机应用数据")?,
    ))?;
    if checked_dir(state)?.parent() != Some(local.as_path())
        || !matches!(
            name(state),
            names::PREVIEW_ID | names::WORKTREE042_ID | names::LOCALRC_ID
        )
    {
        return Err("仅支持本机 WuMode 数据目录".into());
    }
    Ok(local)
}

pub fn scan(state: &Path, live: &impl Fn() -> bool) -> crate::Result<Value> {
    let local = root(state)?;
    let mut rows = vec![];
    let mut skipped = vec![];
    let mut budgets = vec![];
    for t in targets(&local) {
        if !live() {
            return Err("已暂停".into());
        }
        match prepare_in(state, &local, &t, false, live) {
            Ok(mut p) => {
                if !p.budget.is_null() {
                    p.budget["estimate"] = json!(p.bytes);
                    budgets.push(p.budget.take());
                }
                if p.bytes > 0 {
                    rows.push(p.row(&t));
                }
            }
            Err(e) => skipped.push(json!({"path":display(&t.path),"reason":e.to_string()})),
        }
    }
    Ok(json!({"rows":rows,"skipped":skipped,"budgets":budgets}))
}

fn apply(t: &Target, mut plan: Plan, live: &impl Fn() -> bool) -> crate::Result<u64> {
    if t.kind == Type::Database {
        return compact::compact(&t.path, &plan.evidence, live);
    }
    if !live() {
        return Err("已暂停".into());
    }
    if t.kind == Type::Version {
        // Manifest goes last so that a failed unlink never advertises completion.
        plan.handles.rotate_left(1);
    }
    rust_cache::unlink(plan.handles, live)?;
    for p in plan.files {
        if p.try_exists()? {
            return Err("未核实删除结果".into());
        }
    }
    if t.kind == Type::Update {
        updates::verify(&plan.evidence, &t.path)?;
    }
    if t.kind == Type::Model {
        let path = Path::new(plan.evidence[0].as_str().ok_or("正式模型未知")?);
        if json!(key(path)?) != plan.evidence[1] {
            return Err("正式模型已变化".into());
        }
    }
    if t.kind == Type::Version {
        // Remove empty package directories only. Never recurse into added data.
        drop(plan.pins);
        for (dir, id) in plan.dirs.iter().rev() {
            let _parent = crate::scan::local_directory(dir.parent().ok_or("位置已变化")?)?;
            let h = file(dir, true)?;
            if !h.metadata()?.is_dir() || identity(&h)? != *id {
                return Err("目录已变化".into());
            }
            rust_cache::unlink(vec![h], &|| true)?;
        }
        if t.path.try_exists()? {
            return Err("仍有版本目录".into());
        }
    }
    Ok(plan.bytes)
}

fn record(c: &rusqlite::Connection, row: &Value, id: Option<i64>) -> crate::Result<i64> {
    let sealed = local_data(SECRET, &serde_json::to_vec(row)?, true)?;
    if let Some(id) = id {
        c.execute(
            "UPDATE tree_removals SET body=?1 WHERE id=?2",
            rusqlite::params![sealed, id],
        )?;
        Ok(id)
    } else {
        c.execute("INSERT INTO tree_removals(body) VALUES(?)", [sealed])?;
        Ok(c.last_insert_rowid())
    }
}

fn one(
    state: &Path,
    local: &Path,
    t: &Target,
    token: &str,
    live: &impl Fn() -> bool,
) -> crate::Result<Value> {
    if t.kind != Type::Database {
        guard(state, &t.path)?;
        let busy = if t.kind == Type::Update {
            t.path.parent().ok_or("目录失效")?
        } else if t.kind == Type::Model {
            t.path.ancestors().nth(3).ok_or("临时目录未知")?
        } else {
            &t.path
        };
        resources(state, busy, live)?;
    }
    let plan = prepare_in(state, local, t, true, live)?;
    let row = plan.row(t);
    if plan.bytes == 0 || row["token"] != token || !live() {
        return Err("确认清单已变化或操作暂停，请复扫".into());
    }
    let c = removals(state)?;
    let before = available(local);
    let mut entry = json!({"kind":t.label(),"path":display(&t.path),"repo":display(local),"branch":"","branchDeleted":false,
        "branchReason":plan.detail,"files":plan.files.len(),"estimate":plan.bytes,"freeBefore":before,"pending":true,
        "time":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs(),"bytes":0,"appData":true});
    tag(&mut entry);
    let id = record(&c, &entry, None)?;
    let result = apply(t, plan, live);
    let after = available(local);
    entry["freeAfter"] = json!(after);
    entry["freed"] = json!(before.zip(after).map(|(a, b)| b - a));
    match &result {
        Ok(n) => {
            entry["bytes"] = json!(n);
            entry["pending"] = json!(false);
        }
        Err(e) => entry["reason"] = json!(e.to_string()),
    }
    record(&c, &entry, Some(id))?;
    result?;
    Ok(entry)
}

/// Manual API only. Paths and file lists are always rebuilt from allowed roots.
pub fn clean(state: &Path, tokens: &[String], live: &impl Fn() -> bool) -> crate::Result<Value> {
    let local = root(state)?;
    let _lock = MUTATION.lock().map_err(|_| "工作区正忙")?;
    let all = targets(&local);
    let mut seen = BTreeSet::new();
    let mut selected = vec![];
    for token in tokens {
        let target = all
            .iter()
            .find(|t| token.starts_with(&t.id()))
            .ok_or("目标已变化，请复扫")?;
        if token.len() != 128 || !seen.insert(target.id()) {
            return Err("清单无效或重复".into());
        }
        selected.push((target, token));
    }
    if selected.is_empty() {
        return Err("未选择任何项目".into());
    }
    cleanup_task(true, || {
        let mut done = vec![];
        let mut failed = vec![];
        for (t, token) in selected {
            match one(state, &local, t, token, live) {
                Ok(row) => done.push(row),
                Err(e) => failed.push(json!({"path":display(&t.path),"reason":e.to_string()})),
            }
        }
        Ok(json!({"done":done,"failed":failed}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appdata_installs_require_both_pointers_and_the_complete_manifest() -> crate::Result<()> {
        let temp = tempfile::tempdir()?;
        let local = real(temp.path())?;
        let root = local.join("Programs/AI-Collaboration-Board");
        let versions = root.join("versions");
        let bytes = b"client";
        let manifest = serde_json::to_vec(
            &json!({"version":"1.0.0","platform":"win32","arch":"x64",
        "files":[{"path":"bin/client.exe","sha256":format!("{:x}",Sha256::digest(bytes)),"bytes":bytes.len()}]}),
        )?;
        let version = format!(
            "1.0.0-{}",
            &format!("{:x}", Sha256::digest(&manifest))[..12]
        );
        let dir = versions.join(&version);
        fs::create_dir_all(dir.join("bin"))?;
        let exe = dir.join("bin/client.exe");
        fs::write(&exe, bytes)?;
        fs::write(dir.join("package-manifest.json"), manifest)?;
        fs::write(root.join(".package-lock"), b"")?;
        for (marker, v) in [("current", "new"), ("previous", "rollback")] {
            fs::create_dir(versions.join(v))?;
            fs::write(versions.join(v).join("package-manifest.json"), b"{}")?;
            fs::write(
                root.join(format!("{marker}.json")),
                json!({"version":v}).to_string(),
            )?;
        }
        let t = Target {
            kind: Type::Version,
            path: dir.clone(),
        };
        let run = |commit| prepare(&local, &t, commit, &|| true);
        fs::write(dir.join("user.txt"), "extra")?;
        assert!(run(true).is_err());
        fs::remove_file(dir.join("user.txt"))?;
        fs::write(&exe, b"edited")?;
        assert!(run(true).is_err());
        fs::write(&exe, bytes)?;
        fs::write(
            format!("{}:Zone.Identifier", display(&exe)),
            b"[ZoneTransfer]\r\nZoneId=3",
        )?;
        assert!(crate::file_checks::single_stream(&exe).is_err());
        let preview = run(false)?.row(&t);
        fs::write(
            root.join("previous.json"),
            json!({"version":version}).to_string(),
        )?;
        assert_eq!(run(true)?.bytes, 0);
        fs::write(
            root.join("previous.json"),
            json!({"version":"rollback"}).to_string(),
        )?;
        let plan = run(true)?;
        assert_eq!(plan.row(&t), preview);
        apply(&t, plan, &|| true)?;
        assert!(
            !dir.exists() && versions.join("new").exists() && versions.join("rollback").exists()
        );
        Ok(())
    }

    #[test]
    fn appdata_browser_only_removes_the_duplicate_model() -> crate::Result<()> {
        let tmp = tempfile::tempdir()?;
        let local = real(tmp.path())?;
        let temp = local.join("Temp/chrome-example");
        let profile = local.join("Google/Chrome/User Data");
        let rel = "OptGuideOnDeviceModel/1.2.3.4/weights.bin";
        for root in [&temp, &profile] {
            fs::create_dir_all(root.join(rel).parent().unwrap())?;
            fs::write(root.join(rel), vec![1; 8192])?;
            fs::write(root.join("Login Data"), b"keep")?;
        }
        let t = targets(&local).pop().unwrap();
        let preview = prepare(&local, &t, false, &|| true)?.row(&t);
        fs::write(profile.join(rel), vec![2; 8192])?;
        assert!(prepare(&local, &t, true, &|| true).is_err());
        fs::write(profile.join(rel), vec![1; 8192])?;
        let f = File::options()
            .read(true)
            .share_mode(0)
            .open(temp.join(rel))?;
        assert!(prepare(&local, &t, true, &|| true).is_err());
        drop(f);
        let p = prepare(&local, &t, true, &|| true)?;
        assert_eq!(p.row(&t), preview);
        apply(&t, p, &|| true)?;
        assert!(
            !temp.join(rel).exists()
                && profile.join(rel).exists()
                && temp.join("Login Data").exists()
        );
        Ok(())
    }

    #[test]
    fn appdata_cargo_charges_internal_links_once_and_keeps_external_links() -> crate::Result<()> {
        let tmp = tempfile::tempdir()?;
        let local = real(tmp.path())?;
        let repo = local.join("WuMode-Handoff/test/desktop");
        let dir = repo.join("target/debug");
        let unit = dir.join("build/demo/1234567890123456");
        fs::create_dir_all(unit.join("fingerprint"))?;
        fs::create_dir_all(unit.join("out"))?;
        for p in ["Cargo.toml", "Cargo.lock", "target/.rustc_info.json"] {
            fs::write(repo.join(p), "demo")?;
        }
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
        for p in [
            "fingerprint/invoked.timestamp",
            "fingerprint/lib-demo.json",
            "fingerprint/lib-demo",
            "out/demo.d",
        ] {
            fs::write(unit.join(p), "data")?;
        }
        let exe = unit.join("out/demo.exe");
        fs::write(&exe, vec![0; 16384])?;
        fs::write(dir.join("private.txt"), "keep")?;
        fs::hard_link(&exe, dir.join("demo.exe"))?;
        fs::hard_link(&exe, repo.join("external.exe"))?;
        let t = targets(&local).pop().unwrap();
        let outside = prepare(&local, &t, false, &|| true)?;
        assert!(!outside.files.contains(&exe));
        let other = outside.bytes;
        drop(outside);
        let physical = crate::scan::standard(&file(&exe, false)?)?.AllocationSize as u64;
        fs::remove_file(repo.join("external.exe"))?;
        let preview = prepare(&local, &t, false, &|| true)?.row(&t);
        let plan = prepare(&local, &t, true, &|| true)?;
        assert_eq!(preview, plan.row(&t));
        assert!(plan.files.contains(&exe));
        assert_eq!(plan.bytes, other + physical);
        apply(&t, plan, &|| true)?;
        assert!(
            dir.join("private.txt").exists() && !exe.exists() && !dir.join("demo.exe").exists()
        );
        Ok(())
    }
}
