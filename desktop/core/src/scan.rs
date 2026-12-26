use crate::{
    Result,
    listing::Entries,
    refresh::{Refresh, Stamp, Verified},
    store::{Summary, control, inventory},
};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::Storage::FileSystem::*;
use wumode_file_worker::{Request, Worker};

const BLOCK: u32 =
    FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
// Only retain the type of the directory entry already seen in the parent listing.
// Never open Git metadata or walk into an excluded Agent home.
fn marker(
    g: &Grant,
    parent: &Path,
    name: &str,
    attr: u32,
) -> Option<(String, String, &'static str)> {
    if attr & (FILE_ATTRIBUTE_REPARSE_POINT | BLOCK) != 0 || g.collection.is_some() {
        return None;
    }
    let directory = attr & FILE_ATTRIBUTE_DIRECTORY != 0;
    let kind = match name.to_ascii_lowercase().as_str() {
        ".git" if directory => "Git 仓库",
        ".git" => "Git 工作树或子模块",
        ".codex" | ".dsh" | ".claude" | ".gemini" | ".opencode" | ".antigravity" | ".grok"
        | ".codebuddy"
        | ".codex-home" | ".dsh-home" | ".hermes" | ".cursor" | ".windsurf" | ".cline" | ".roo"
        | ".aider" | ".continue" | ".kiro" | ".qwen" | ".trae" | ".kilo" | ".copilot"
        | ".openclaw"
            if directory =>
        {
            "受保护的工具目录"
        }
        _ => return None,
    };
    if g.excludes
        .contains(&parent.join(name).to_string_lossy().to_lowercase())
    {
        return None;
    }
    let rel = parent.strip_prefix(&g.root).ok()?.to_str()?;
    let key = format!("{}{rel}", g.prefix);
    Some((key.trim_end_matches('\\').to_owned(), name.to_owned(), kind))
}
#[derive(serde::Serialize, Default)]
pub struct AgentUsage {
    name: String,
    files: u64,
    bytes: u64,
    sessions: u64,
    skills: u64,
    plugins: u64,
    configs: u64,
    incomplete: bool,
}
impl AgentUsage {
    fn measure(
        &mut self,
        dir: &Path,
        depth: u8,
        area: &str,
        budget: &mut usize,
        live: &impl Fn() -> bool,
    ) -> Result<()> {
        if depth > 16 || *budget == 0 {
            self.incomplete = true;
            return Ok(());
        }
        let mut list = Entries::open(dir)?;
        while let Some(item) = list.next() {
            if *budget == 0 || (*budget % 256 == 0 && !live()) {
                self.incomplete = true;
                break;
            }
            *budget -= 1;
            let Ok((name, attr)) = item else {
                self.incomplete = true;
                continue;
            };
            let Some(name) = name.to_str() else { continue };
            if attr & (BLOCK | FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                self.incomplete = true;
                continue;
            }
            let lower = name.to_ascii_lowercase();
            // The separate, native-confirmed usage probe counts names and lengths only.
            // Keep normal scans and every cleanup route out of these directories.
            let session_root = depth == 0
                && attr & FILE_ATTRIBUTE_DIRECTORY != 0
                && matches!(lower.as_str(), "sessions" | "archived_sessions");
            if private(name) && !session_root {
                continue;
            }
            if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
                let next = if depth == 0 { lower.as_str() } else { area };
                if !matches!(
                    next,
                    "sessions"
                        | "archived_sessions"
                        | "projects"
                        | "skills"
                        | "plugins"
                        | "agents"
                        | "extensions"
                        | "logs"
                        | "cache"
                        | "worktrees"
                        | "mcp"
                        | "tmp"
                        | "history"
                        | "conversations"
                ) {
                    continue;
                }
                let path = dir.join(name);
                let Ok(_pin) = open(&path, true) else {
                    self.incomplete = true;
                    continue;
                };
                if self.measure(&path, depth + 1, next, budget, live).is_err() {
                    self.incomplete = true
                }
                continue;
            }
            if matches!(
                lower.as_str(),
                "mcp.json" | "mcp_config.json" | ".mcp.json" | "mcp_servers.json"
            ) {
                self.configs += 1
            } else if depth == 0 {
                continue;
            }
            if lower == "skill.md" {
                self.skills += 1
            }
            if lower == "plugin.json" {
                self.plugins += 1
            }
            if matches!(
                area,
                "sessions" | "archived_sessions" | "conversations" | "projects" | "history"
            ) && (lower.ends_with(".jsonl") || lower.ends_with(".json"))
            {
                self.sessions += 1
            }
            self.files += 1;
            self.bytes = self.bytes.saturating_add(list.logical_size());
        }
        Ok(())
    }
}
pub(crate) const AGENT_NAMES: &[&str] = &[
    ".codex",
    ".codex-home",
    ".claude",
    ".gemini",
    ".hermes",
    ".dsh",
    ".dsh-home",
    ".grok",
    ".codebuddy",
    ".cursor",
    ".opencode",
    ".windsurf",
    ".cline",
    ".roo",
    ".aider",
    ".continue",
    ".kiro",
    ".qwen",
    ".trae",
    ".kilo",
    ".copilot",
    ".openclaw",
    ".antigravity",
    ".agents",
    ".workbuddy",
    ".codebuddy",
    ".augment",
    ".goose",
    ".vscode",
    ".vscode-insiders",
    ".lmstudio",
    ".ollama",
];
pub fn agent_usage(dir: &Path, live: impl Fn() -> bool) -> Result<Vec<AgentUsage>> {
    let base = crate::tools::package::profile()?;
    let _pins = local_directory(&base)?;
    let excluded = cleanup::exclusions(dir)?;
    let mut result = vec![];
    for &name in AGENT_NAMES {
        if !live() {
            return Err("hidden".into());
        }
        let root = base.join(name);
        let Ok(_pin) = open(&root, true) else {
            continue;
        };
        let path = PathBuf::from(root.canonicalize()?.to_string_lossy().to_lowercase());
        if excluded
            .iter()
            .any(|e| path.starts_with(e) || e.starts_with(&path))
        {
            continue;
        }
        let mut row = AgentUsage {
            name: name.to_string(),
            ..Default::default()
        };
        if row.measure(&root, 0, "", &mut 50000, &live).is_err() {
            row.incomplete = true
        }
        result.push(row)
    }
    result.sort_by_key(|r| std::cmp::Reverse(r.bytes));
    Ok(result)
}
#[test]
fn usage_only_counts_metadata_after_opt_in() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::create_dir(dir.path().join("sessions"))?;
    fs::write(dir.path().join("sessions").join("demo.jsonl"), b"abc")?;
    fs::write(
        dir.path().join("sessions").join("auth.json"),
        b"do not count",
    )?;
    assert!(private("sessions"));
    let mut usage = AgentUsage::default();
    usage.measure(dir.path(), 0, "", &mut 1000, &|| true)?;
    assert_eq!((usage.sessions, usage.files, usage.bytes), (1, 1, 3));
    Ok(())
}
fn diagnostic(
    g: &Grant,
    parent: &Path,
    name: &str,
    error: &io::Error,
) -> Option<(String, String, &'static str)> {
    if g.collection.is_some() || private(name) || name.chars().any(char::is_control) {
        return None;
    }
    let rel = parent.strip_prefix(&g.root).ok()?.to_str()?;
    let reason = match error.raw_os_error() {
        Some(5) => "!权限不足，请检查访问权限",
        Some(32 | 33) => "!文件被占用，请关闭使用它的程序",
        Some(2 | 3) => "!项目已移动或不存在",
        _ => "!无法访问，请检查磁盘和文件状态",
    };
    Some((
        format!("{}{rel}", g.prefix)
            .trim_end_matches('\\')
            .to_owned(),
        name.to_owned(),
        reason,
    ))
}
fn insert_marker(tx: &rusqlite::Connection, id: i64, m: &(String, String, &str)) -> Result<()> {
    tx.prepare_cached("INSERT OR REPLACE INTO discovery_markers VALUES(?,?,?,?)")?
        .execute(params![id, m.0, m.1, m.2])?;
    Ok(())
}
pub(crate) fn private(name: &str) -> bool {
    let s = name.trim_end_matches([' ', '.']).to_ascii_lowercase();
    matches!(
        s.as_str(),
        ".hermes"
            | ".cursor"
            | ".windsurf"
            | ".cline"
            | ".roo"
            | ".aider"
            | ".continue"
            | ".kiro"
            | ".qwen"
            | ".trae"
            | ".kilo"
            | ".copilot"
            | ".openclaw"
            | ".codex"
            | ".dsh"
            | ".codex-internal"
            | ".codex-home"
            | ".dsh-home"
            | ".claude"
            | ".gemini"
            | ".opencode"
            | ".antigravity"
            | ".grok"
            | ".codebuddy"
            | ".ssh"
            | ".aws"
            | ".gnupg"
            | ".git"
            | ".wumode"
            | ".witchup"
            | ".wumode-vault-hold"
            | ".witchup-vault-hold"
            | ".wumode-held-pnpm"
            | ".wumode-held-uv"
            | ".witchup-held-pnpm"
            | ".witchup-held-uv"
            | ".disksense-hold"
            | "sessions"
            | "archived_sessions"
            | "session_index.jsonl"
            | "session_index.json"
            | "sessions_index.json"
            | "sessions_index.jsonl"
            | "sessions-index.json"
            | "sessions-index.jsonl"
            | "session-index.json"
            | "session-index.jsonl"
            | "history.jsonl"
            | "credentials.json"
            | "credentials.yml"
            | "credentials.yaml"
            | ".credentials.yaml"
            | ".credentials.yml"
            | ".credentials.json"
            | "credentials"
            | "token"
            | "stored_tokens"
            | ".npmrc"
            | ".netrc"
            | ".kube"
            | ".azure"
            | ".docker"
            | "auth.json"
            | "wumode.db"
            | "witchup.db"
            | "inventory.db"
    ) || s == ".env"
        || s.starts_with(".wumode-held-")
        || s.starts_with(".witchup-held-")
        || s.ends_with(".wumode-parked")
        || s.ends_with(".witchup-parked")
        || s.starts_with(".env.")
        || [
            ".db-wal",
            ".db-shm",
            ".db-journal",
            ".sqlite-wal",
            ".sqlite-shm",
            ".sqlite-journal",
            ".sqlite3-wal",
            ".sqlite3-shm",
            ".sqlite3-journal",
        ]
        .iter()
        .any(|suffix| s.ends_with(suffix))
        || [".pem", ".key", ".dpapi"].iter().any(|x| s.ends_with(x))
}
fn category(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "db" | "sqlite" | "sqlite3" | "vhdx" | "sys" => "protected",
        "log" | "dmp" | "tmp" => "temporary",
        _ => "other",
    }
}
pub(crate) fn open(path: &Path, dir: bool) -> io::Result<File> {
    let flags = FILE_FLAG_OPEN_REPARSE_POINT | if dir { FILE_FLAG_BACKUP_SEMANTICS } else { 0 };
    let file = File::options()
        .read(true)
        .share_mode(if dir {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        } else {
            FILE_SHARE_READ
        })
        .custom_flags(flags)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | BLOCK) != 0 || meta.is_dir() != dir
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}
pub(crate) fn links(file: &File) -> io::Result<u32> {
    Ok(standard(file)?.NumberOfLinks)
}
pub(crate) fn standard(file: &File) -> io::Result<FILE_STANDARD_INFO> {
    let mut info = FILE_STANDARD_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStandardInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}
/// Reject UNC and device paths before any canonicalization, and reject mapped
/// network drives before opening them. Keep parents pinned while resolving.
pub(crate) fn local_directory(path: &Path) -> Result<Vec<File>> {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Err("local path required".into());
    };
    let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
        return Err("local drive required".into());
    };
    if !path.is_absolute()
        || path.components().any(|c| {
            matches!(c, Component::ParentDir)
                || matches!(c,Component::Normal(s) if s.to_string_lossy().contains(':'))
        })
    {
        return Err("unsupported path".into());
    }
    let root = [drive as u16, 58, 92, 0];
    if !matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    ) {
        return Err("unsupported volume".into());
    }
    let mut pins = Vec::new();
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        pins.push(open(ancestor, true)?);
    }
    Ok(pins)
}
pub struct Image {
    pub path: PathBuf,
    pub digest: [u8; 32],
}
pub mod skill_roots;
pub mod cache;
#[path = "cleanup.rs"]
pub mod cleanup;
pub mod edits;
mod journal;
pub mod mft;
pub mod observer;
pub mod projects;
mod quick;
pub mod duplicates;
pub mod saved;
#[derive(Clone)]
pub struct Grant {
    root: PathBuf,
    excludes: Vec<String>,
    live: Arc<AtomicBool>,
    hash: bool,
    extra: Vec<Grant>,
    prefix: String,
    quick: bool,
    background: bool,
    journal: bool,
    mft: Option<mft::Request>,
    layout: Option<Arc<mft::Table>>,
    minimum: u64,
    collection: Option<bool>,
    pins: Arc<Vec<File>>,
    _exclusion_pins: Arc<Vec<File>>,
}
fn review(path: &Path, file: &File) -> &'static str {
    let parts = path
        .components()
        .map(|p| p.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect::<Vec<_>>();
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if parts.iter().any(|p| {
        matches!(
            p.as_str(),
            "documents"
                | "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "outputs"
                | "inputs"
                | ".git"
                | "worktrees"
                | "blobs"
                | "snapshots"
                | "xwechat_files"
        )
    }) || matches!(
        ext.as_str(),
        "vhdx"
            | "img"
            | "sys"
            | "db"
            | "sqlite"
            | "sqlite3"
            | "vmdk"
            | "vdi"
            | "safetensors"
            | "gguf"
            | "ckpt"
            | "pt"
            | "onnx"
            | "pth"
    ) || links(file).ok() != Some(1)
    {
        return "protect";
    }
    let Ok(age) = file
        .metadata()
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().unwrap_or_default().as_secs() / 86400)
    else {
        return "keep";
    };
    if age >= 14
        && matches!(
            ext.as_str(),
            "part" | "crdownload" | "incomplete" | "downloadinprogress"
        )
    {
        return "download";
    }
    if age >= 30
        && matches!(ext.as_str(), "tmp" | "dmp" | "log")
        && parts
            .iter()
            .any(|s| matches!(s.as_str(), "cache" | "logs" | "temp" | "crashdumps" | "tmp"))
    {
        return "temporary";
    }
    "keep"
}
fn location_stamp(file: &File, relative: &str) -> Result<[u8; 32]> {
    let mut info = FILE_ID_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    let meta = file.metadata()?;
    let mut h = Sha256::new();
    h.update(info.VolumeSerialNumber.to_le_bytes());
    h.update(info.FileId.Identifier);
    h.update(meta.creation_time().to_le_bytes());
    h.update(meta.last_write_time().to_le_bytes());
    h.update(meta.len().to_le_bytes());
    h.update(relative);
    Ok(h.finalize().into())
}
impl Grant {
    pub fn background(mut self) -> Self {
        self.background = true;
        self
    }

    /// User exclusions must be actual subdirectories of this selection.
    /// Validate pinned canonical identities before the worker can start.
    pub fn inventory(
        root: &Path,
        state: &Path,
        private_roots: &[PathBuf],
        hash: bool,
    ) -> Result<Self> {
        let excludes = std::iter::once(state.to_owned())
            .chain(private_roots.iter().cloned())
            .collect::<Vec<_>>();
        let grant = Self::local(root, &excludes, hash)?;
        let base = grant.root.to_string_lossy().to_lowercase();
        if grant
            .excludes
            .iter()
            .skip(1)
            .any(|p| !Path::new(p).starts_with(&base))
        {
            return Err("outside selected root".into());
        }
        Ok(grant)
    }
    pub fn allows_hashing(&self) -> bool {
        self.active() && self.hash
    }
    /// Only after separate confirmation of volume-wide nameless USN access.
    pub fn allow_journal(mut self) -> Self {
        self.journal = self.quick && self.extra.is_empty();
        self
    }
    pub fn quick(mut self) -> Result<Self> {
        if self.roots().any(|g| g.hash) {
            return Err("quick scan is metadata only".into());
        }
        self.quick = true;
        Ok(self)
    }
    pub fn collection(mut self, models: bool) -> Self {
        self.collection = Some(models);
        self
    }
    pub fn combine(mut roots: Vec<Self>, minimum: u64) -> Result<Self> {
        if roots.is_empty() || ![0, 1, 4, 16, 64, 100, 512].contains(&minimum) {
            return Err("invalid plan".into());
        }
        roots.sort_by_key(|g| g.root.to_string_lossy().to_lowercase());
        let live = roots[0].live.clone();
        let mut paths: Vec<PathBuf> = Vec::new();
        let multi = roots.len() > 1;
        let hash = roots[0].hash;
        for (i, g) in roots.iter_mut().enumerate() {
            g.check()?;
            let path = PathBuf::from(g.root.to_string_lossy().to_lowercase());
            if g.quick
                || g.hash != hash
                || !g.prefix.is_empty()
                || paths
                    .iter()
                    .any(|a| path.starts_with(a) || a.starts_with(&path))
            {
                return Err("overlapping or incompatible roots".into());
            }
            paths.push(path);
            g.live = live.clone();
            g.minimum = minimum * 1048576;
            if multi {
                g.prefix = format!("{}盘-{}\\", g.capacity()?.0, i + 1)
            }
        }
        let mut first = roots.remove(0);
        first.extra = roots;
        Ok(first)
    }
    fn roots(&self) -> impl Iterator<Item = &Self> {
        std::iter::once(self).chain(&self.extra)
    }
    pub fn ranges(&self) -> Vec<String> {
        self.roots()
            .map(|g| {
                let name = g.root.to_string_lossy();
                let label = name.strip_prefix(r"\\?\").unwrap_or(&name);
                if g.prefix.is_empty() {
                    label.to_owned()
                } else {
                    format!("{} · {label}", g.prefix.trim_end_matches('\\'))
                }
            })
            .collect()
    }
    /// Resolve an integer from the published inventory under a new native grant.
    /// Keep every ancestor and the leaf pinned until Shell has consumed the ID.
    pub fn locate(
        &self,
        dir: &Path,
        id: i64,
        entry: i64,
        show: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<()> {
        self.check_root()?;
        let scope: Vec<u8> =
            control(dir)?
                .query_row("SELECT scope FROM baselines WHERE id=?", [id], |r| r.get(0))?;
        if self.scope()? != scope {
            return Err("wrong scan root".into());
        }
        crate::store::published(dir, id, |tx| {
            let (relative,stamp):(String,Vec<u8>)=tx.query_row("SELECT e.path,l.stamp FROM entries e JOIN locations l ON l.run=e.run AND l.entry=e.rowid WHERE e.run=? AND e.rowid=?",params![id,entry],|r|Ok((r.get(0)?,r.get(1)?)))?;
            if relative.contains(['/', ':', '\0'])
                || relative.split('\\').any(|p| {
                    p.is_empty()
                        || p.ends_with([' ', '.'])
                        || private(p)
                        || p.chars().any(char::is_control)
                })
            {
                return Err("unsupported entry".into());
            }
            let path = self.root.join(&relative);
            if !path.starts_with(&self.root)
                || self
                    .excludes
                    .iter()
                    .any(|e| Path::new(&path.to_string_lossy().to_lowercase()).starts_with(e))
            {
                return Err("excluded".into());
            }
            let _pins = local_directory(path.parent().ok_or("missing parent")?)?;
            let file = open(&path, false)?;
            if links(&file)? != 1 || location_stamp(&file, &relative)?[..] != stamp {
                return Err("changed entry".into());
            }
            self.check_root()?;
            show(&path)
        })
    }
    fn check_root(&self) -> Result<()> {
        self.check()?;
        let current = open(&self.root, true)?;
        if self.scope_for(&current)? != self.scope()? {
            return Err(io::Error::from_raw_os_error(1167).into());
        }
        Ok(())
    }
    fn index_scope(&self) -> Result<Vec<u8>> {
        self.check_root()?;
        let mut scope = self.scope()?;
        if !self.extra.is_empty() || self.collection.is_some() {
            let mut h = Sha256::new();
            h.update(b"multi-root-v1");
            for g in self.roots() {
                g.check_root()?;
                h.update(g.scope()?);
                h.update([match g.collection {
                    None => 0,
                    Some(true) => 1,
                    Some(false) => 2,
                }]);
            }
            scope = h.finalize().to_vec();
        }
        if self.quick {
            scope.extend_from_slice(b"quick-v1");
        }
        Ok(scope)
    }
    pub fn scope(&self) -> Result<Vec<u8>> {
        self.scope_for(self.pins.last().ok_or("missing scope pin")?)
    }
    fn scope_for(&self, root: &File) -> Result<Vec<u8>> {
        let mut info = FILE_ID_INFO::default();
        if unsafe {
            GetFileInformationByHandleEx(
                root.as_raw_handle(),
                FileIdInfo,
                std::ptr::from_mut(&mut info).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let mut hash = Sha256::new();
        // A stricter exclusion policy must not appear as deleted user data.
        hash.update(b"inventory-v2");
        hash.update(info.VolumeSerialNumber.to_le_bytes());
        hash.update(info.FileId.Identifier);
        for path in &self.excludes {
            hash.update(path);
            hash.update([0])
        }
        Ok(hash.finalize().to_vec())
    }
    /// Mint only from a local user selection. Never accept paths via web IPC.
    pub fn local(root: &Path, excludes: &[PathBuf], hash: bool) -> Result<Self> {
        Self::local_checked(root, excludes, hash, false)
    }
    fn local_checked(root: &Path, excludes: &[PathBuf], hash: bool, skills: bool) -> Result<Self> {
        let permitted = |path: &Path| {
            if skills {
                !hash && skill_roots::allowed(path)
            } else {
                !path.components().any(|c| private(&c.as_os_str().to_string_lossy()))
            }
        };
        if !root.is_absolute() || !permitted(root) {
            return Err("private or relative root".into());
        }
        let pins = Arc::new(local_directory(root)?);
        let root = fs::canonicalize(root)?;
        if !root.to_string_lossy().starts_with(r"\\?\")
            || root.to_string_lossy().starts_with(r"\\?\UNC\")
            || !permitted(&root)
        {
            return Err("unsupported root".into());
        }
        let mut exclusion_pins = Vec::new();
        let excludes = excludes
            .iter()
            .map(|p| -> Result<String> {
                exclusion_pins.extend(local_directory(p)?);
                Ok(fs::canonicalize(p)?.to_string_lossy().to_lowercase())
            })
            .collect::<Result<Vec<_>>>()?;
        if excludes
            .iter()
            .any(|s| Path::new(&root.to_string_lossy().to_lowercase()).starts_with(s))
        {
            return Err("excluded root".into());
        }
        Ok(Self {
            root,
            excludes,
            live: Arc::new(AtomicBool::new(true)),
            hash,
            extra: vec![],
            prefix: String::new(),
            minimum: 0,
            quick: false,
            background: false,
            journal: false,
            mft: None,
            layout: None,
            collection: None,
            pins,
            _exclusion_pins: Arc::new(exclusion_pins),
        })
    }
    /// One point-in-time quota reading. Never enumerate the directory.
    pub fn capacity(&self) -> Result<(char, u64, u64)> {
        use std::{
            os::windows::ffi::OsStrExt,
            path::{Component, Prefix},
        };
        self.check_root()?;
        let Some(Component::Prefix(prefix)) = self.root.components().next() else {
            return Err("unsupported volume".into());
        };
        let Prefix::VerbatimDisk(letter) = prefix.kind() else {
            return Err("unsupported volume".into());
        };
        let mut path: Vec<u16> = self.root.as_os_str().encode_wide().collect();
        if path.last() != Some(&(b'\\' as u16)) {
            path.push(b'\\' as u16);
        }
        path.push(0);
        let (mut free, mut total) = (0, 0);
        if unsafe {
            GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        self.check_root()?;
        if total == 0 || free > total {
            return Err("inconsistent capacity".into());
        }
        Ok((letter.to_ascii_uppercase() as char, total, free))
    }
    pub fn revoke(&self) {
        self.live.store(false, Ordering::SeqCst)
    }
    pub fn active(&self) -> bool {
        self.live.load(Ordering::SeqCst)
    }
    fn check(&self) -> io::Result<()> {
        if !self.active() {
            Err(io::ErrorKind::PermissionDenied.into())
        } else {
            Ok(())
        }
    }
}
struct Pending {
    key: Option<Stamp>,
    cached: Option<Verified>,
    request: Request,
    file: File,
    path: PathBuf,
    category: &'static str,
}
struct Walker<'a> {
    refresh: Option<&'a mut Refresh>,
    pending: Vec<Pending>,
    grant: &'a Grant,
    worker: &'a mut Option<Worker>,
    launch: &'a dyn Fn() -> io::Result<Worker>,
    db: &'a rusqlite::Transaction<'a>,
    summary: &'a mut Summary,
    progress: &'a mut dyn FnMut(&Summary, Option<&Worker>),
}
impl Walker<'_> {
    fn walk(&mut self, path: &Path, depth: u16) -> Result<()> {
        self.grant.check()?;
        if depth > 128 {
            self.summary.errors += 1;
            return Ok(());
        }
        if let Some(r) = &mut self.refresh {
            r.watch(path);
        }
        let listing = match Entries::open(path) {
            Ok(x) => x,
            Err(e) if depth == 0 => return Err(e.into()),
            Err(e) => {
                if self.summary.errors < 100
                    && let (Some(parent), Some(name)) =
                        (path.parent(), path.file_name().and_then(|n| n.to_str()))
                    && let Some(m) = diagnostic(self.grant, parent, name, &e)
                {
                    insert_marker(self.db, self.summary.id, &m)?
                }
                self.summary.errors += 1;
                return Ok(());
            }
        };
        for entry in listing {
            self.grant.check()?;
            let Ok((name, attr)) = entry else {
                self.summary.errors += 1;
                continue;
            };
            let Some(name) = name.to_str() else {
                self.summary.errors += 1;
                continue;
            };
            let p = path.join(name);
            if private(name)
                && let Some(m) = marker(self.grant, path, name, attr)
            {
                insert_marker(self.db, self.summary.id, &m)?
            }
            if private(name)
                || self
                    .grant
                    .excludes
                    .contains(&p.to_string_lossy().to_lowercase())
            {
                self.summary.excluded += 1;
                continue;
            }
            if attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                self.summary.links += 1;
                continue;
            }
            if attr & BLOCK != 0 {
                self.summary.offline += 1;
                continue;
            }
            let directory = attr & FILE_ATTRIBUTE_DIRECTORY != 0;
            let file = match open(&p, directory) {
                Ok(f) => f,
                Err(e) => {
                    if self.summary.errors < 100
                        && let Some(m) = diagnostic(self.grant, path, name, &e)
                    {
                        insert_marker(self.db, self.summary.id, &m)?
                    }
                    self.summary.errors += 1;
                    continue;
                }
            };
            if directory {
                self.walk(&p, depth + 1)?;
                drop(file);
                continue;
            }
            let Ok(nlinks) = links(&file) else {
                self.summary.errors += 1;
                continue;
            };
            let category = category(&p);
            if let Some(models) = self.grant.collection {
                let allowed = if models {
                    crate::models::category(&p, file.metadata()?.len(), category)
                        .starts_with("model")
                } else {
                    p.extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("json"))
                };
                if !allowed {
                    continue;
                }
            }
            let hash = self.grant.hash
                && self.grant.collection != Some(false)
                && nlinks == 1
                && category != "protected"
                && file.metadata()?.len() >= self.grant.minimum.max(1);
            let (key, cached) = match &mut self.refresh {
                Some(r) if hash => r.observe(&p, &file),
                _ => (None, None),
            };
            let req = Request {
                job: self.summary.id as u64,
                sequence: self.summary.files + self.pending.len() as u64 + 1,
                hash: hash && cached.is_none(),
            };
            self.pending.push(Pending {
                request: req,
                key,
                cached,
                file,
                path: p,
                category,
            });
            // Return the first progress event promptly. Then submit up to
            // 32 files, stopping at progress boundaries for cancellation.
            if self.summary.files == 0
                || (self.summary.files + self.pending.len() as u64).is_multiple_of(32)
            {
                self.flush()?
            }
        }
        if depth == 0 {
            self.flush()?
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        // Only a reconciliation batch with a verified stamp for every file
        // can avoid dispatch. Re-read sizes by handle, never file content.
        let all_cached = self.pending.iter().all(|p| p.cached.is_some());
        let replies = if all_cached {
            self.pending
                .iter()
                .map(|p| {
                    self.grant.check()?;
                    let meta = standard(&p.file)?;
                    let saved = p.cached.ok_or(io::Error::other("missing worker result"))?;
                    if meta.NumberOfLinks != 1
                        || u64::try_from(meta.EndOfFile).ok() != Some(saved.logical)
                        || u64::try_from(meta.AllocationSize).ok() != saved.allocated
                    {
                        return Err(io::Error::other("unstable file"));
                    }
                    Ok(wumode_file_worker::Response {
                        logical: saved.logical,
                        allocated: saved.allocated,
                        digest: Some(saved.digest),
                    })
                })
                .collect::<io::Result<Vec<_>>>()?
        } else {
            let inputs: Vec<_> = self.pending.iter().map(|p| (p.request, &p.file)).collect();
            if self.worker.is_none() {
                *self.worker = Some((self.launch)()?);
            }
            self.worker
                .as_mut()
                .ok_or("worker unavailable")?
                .inspect_batch(&inputs, || self.grant.active())?
        };
        if replies.len() != self.pending.len() {
            return Err("incomplete batch".into());
        }
        let mut insert = self
            .db
            .prepare_cached("INSERT INTO entries VALUES(?,?,?,?,?,?)")?;
        let mut locate = self
            .db
            .prepare_cached("INSERT INTO locations(run,entry,stamp,advice) VALUES(?,?,?,?)")?;
        for (item, result) in self.pending.drain(..).zip(replies) {
            self.grant.check()?;
            let relative = item
                .path
                .strip_prefix(&self.grant.root)?
                .to_str()
                .ok_or("invalid path")?;
            // A mixed batch still receives Worker metadata for cache hits.
            if !all_cached
                && let Some(saved) = item.cached
                && (result.logical != saved.logical
                    || result.allocated != saved.allocated
                    || links(&item.file)? != 1)
            {
                return Err("cached metadata changed".into());
            }
            let digest = item.cached.map(|s| s.digest).or(result.digest);
            if let (Some(key), Some(d), Some(r)) = (item.key, digest, &mut self.refresh) {
                self.summary.usn_checked += 1;
                self.summary.reused += u64::from(item.cached.is_some());
                r.remember(
                    item.path.clone(),
                    key,
                    Verified {
                        digest: d,
                        logical: result.logical,
                        allocated: result.allocated,
                    },
                )
            }
            insert.execute(params![
                self.summary.id,
                format!("{}{relative}", self.grant.prefix),
                result.logical,
                result.allocated,
                crate::models::category(Path::new(relative), result.logical, item.category),
                digest.as_ref().map(|v| v.as_slice())
            ])?;
            if let Ok(stamp) = location_stamp(&item.file, relative) {
                locate.execute(params![
                    self.summary.id,
                    self.db.last_insert_rowid(),
                    stamp,
                    review(&item.path, &item.file)
                ])?;
            }
            self.summary.files += 1;
            self.summary.bytes = self
                .summary
                .bytes
                .checked_add(result.logical)
                .ok_or("size overflow")?;
            self.summary.allocated = self
                .summary
                .allocated
                .zip(result.allocated)
                .and_then(|(a, b)| a.checked_add(b));
            if self.summary.files == 1 || self.summary.files.is_multiple_of(32) {
                (self.progress)(self.summary, self.worker.as_ref())
            }
        }
        Ok(())
    }
}
pub fn scan(
    dir: &Path,
    image: &Image,
    grant: &Grant,
    mut progress: impl FnMut(&Summary),
) -> Result<Summary> {
    run_scan(dir, image, grant, None, |s, _| progress(s))
}
pub fn scan_measured(
    dir: &Path,
    image: &Image,
    grant: &Grant,
    mut sample: impl FnMut(&Summary, Option<(usize, usize)>),
) -> Result<Summary> {
    run_scan(dir, image, grant, None, |s, w| {
        sample(s, w.and_then(|worker| worker.working_sets().ok()))
    })
}
/// Repeat the authorized enumeration once to catch changes during hashing.
/// Only reuse within this call and with an intact first checkpoint.
pub fn scan_reconciled(
    dir: &Path,
    image: &Image,
    grant: &Grant,
    mut progress: impl FnMut(&Summary),
) -> Result<Summary> {
    if !grant.hash {
        return Err("content permission required".into());
    }
    let mut cache = Refresh::new();
    let first = run_scan(dir, image, grant, Some(&mut cache), |s, _| progress(s))?;
    grant.check()?;
    let valid = first.errors + first.links + first.offline == 0
        && inventory(dir)?.query_row(
            "SELECT EXISTS(SELECT 1 FROM checkpoint WHERE run=? AND files=? AND bytes=?)",
            params![first.id, first.files, first.bytes],
            |r| r.get::<_, bool>(0),
        )?;
    cache.review();
    run_scan(dir, image, grant, valid.then_some(&mut cache), |s, _| {
        progress(s)
    })
}
fn run_scan(
    dir: &Path,
    image: &Image,
    grant: &Grant,
    mut refresh: Option<&mut Refresh>,
    mut progress: impl FnMut(&Summary, Option<&Worker>),
) -> Result<Summary> {
    grant.check()?;
    let storage = fs::canonicalize(dir)?;
    for grant in grant.roots() {
        if storage.starts_with(&grant.root)
            && !grant
                .excludes
                .contains(&storage.to_string_lossy().to_lowercase())
        {
            return Err("database within scope".into());
        }
    }

    let c = control(dir)?;
    c.execute("INSERT INTO scans(status) VALUES('pending')", [])?;
    let id = c.last_insert_rowid();
    let result = (|| -> Result<Summary> {
        let scope = grant.index_scope()?;
        let sealed = crate::coordinator::local_data(
            crate::store::range_key(id),
            &serde_json::to_vec(&grant.ranges())?,
            true,
        )?;
        c.execute("INSERT INTO scan_ranges VALUES(?,?)", params![id, sealed])?;
        let previous = c
            .query_row(
                "SELECT id,files,bytes FROM scans JOIN baselines USING(id) JOIN scan_policy USING(id)
 WHERE policy=?2 AND status='complete' AND scope=?1 AND errors=0 AND offline=0 AND links=0
 ORDER BY id DESC LIMIT 1",
                params![scope,if grant.quick{4}else{3}],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let launch = || {
            let worker = Worker::spawn(&image.path, image.digest, |l| {
                c.execute(
                    "UPDATE scans SET pid=?,birth=?,status='running' WHERE id=?",
                    params![l.pid, l.created, id],
                )
                .map_err(io::Error::other)?;
                grant.check()
            })?;
            if grant.background {
                worker.background()?;
            }
            Ok::<_, io::Error>(worker)
        };
        let mut worker = if grant.quick || refresh.as_deref().is_some_and(Refresh::reviewing) {
            None
        } else {
            Some(launch()?)
        };
        let mut idx = inventory(dir)?;
        // Take the writer slot before reading a baseline. Otherwise a cleanup
        // commit between the first read and write can cause SQLITE_BUSY_SNAPSHOT.
        let tx = idx.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut summary = Summary {
            id,
            status: "running".into(),
            started: c.query_row("SELECT started FROM scans WHERE id=?", [id], |r| r.get(0))?,
            allocated: (!grant.quick).then_some(0),
            quick: grant.quick,
            content_check: grant.hash && !grant.quick,
            ..Default::default()
        };
        progress(&summary, worker.as_ref());
        if grant.quick {
            // A partial inventory may seed a directory cache, never a comparison.
            let seed = if grant.journal || grant.mft.is_some() {
                c.query_row(
                    "SELECT id,files,bytes FROM scans JOIN baselines USING(id) JOIN scan_policy USING(id)
                     WHERE policy=4 AND scope=?1 AND status IN ('complete','partial')
                     ORDER BY id DESC LIMIT 1",
                    params![scope],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                ).optional()?
            } else {
                None
            };
            journal::index(grant, &tx, &mut summary, seed, previous, |s| {
                progress(s, None)
            })?;
        } else {
            let roots: Vec<_> = grant.roots().collect();
            for batch in roots.chunks(32) {
                grant.check()?;
                for &grant in batch {
                    Walker {
                        refresh: refresh.as_deref_mut(),
                        pending: Vec::with_capacity(32),
                        grant,
                        worker: &mut worker,
                        launch: &launch,
                        db: &tx,
                        summary: &mut summary,
                        progress: &mut progress,
                    }
                    .walk(&grant.root, 0)?;
                }
            }
        }
        grant.check()?;
        if let Some(worker) = worker {
            worker.finish()?;
        }
        for g in grant.roots() {
            g.check_root()?;
        }
        // An online root with unavailable entries still has a useful
        // partial listing. It cannot supersede a complete comparison base.
        summary.status = if summary.offline > 0 || summary.errors > 0 {
            "partial"
        } else {
            "complete"
        }
        .into();
        tx.execute(
            "INSERT INTO checkpoint VALUES(?,?,?)",
            params![id, summary.files, summary.bytes],
        )?;
        if let Some(used) = summary.mft_directories {
            tx.execute("INSERT INTO mft_usage VALUES(?,?)", params![id, used])?;
        }
        if let Some(previous) = previous
            && summary.errors == 0
            && summary.offline == 0
            && summary.links == 0
            && summary.change.is_none()
        {
            summary.change = crate::store::difference(&tx, previous, id)?;
        }
        summary.skill_totals = skill_roots::totals(&c, &tx, grant, &summary)?;
        grant.check()?;
        tx.commit()?;
        // Keep the previous index visible until the durable control record is published.
        // Obtain the writer slot before the last grant check: a revoke may have
        // arrived while the control DB was busy. Roll back instead of publishing.
        let publication = c.unchecked_transaction()?;
        if grant.collection.is_none(){crate::store::remember_drives(&publication,id,&grant.ranges())?;}
        publication.execute(
            "INSERT INTO scan_policy(id,policy) VALUES(?,?)",
            [id, if grant.quick { 4 } else { 3 }],
        )?;
        publication.execute(
            "INSERT INTO scan_content_check VALUES(?,?)",
            params![id, summary.content_check],
        )?;
        duplicates::remember(&publication, id, grant)?;
        skill_roots::publish(&publication, grant, &summary)?;
        let ch = summary.change.as_ref();
        publication.execute(
            "INSERT INTO baselines VALUES(?,?,?,?,?,?)",
            params![
                id,
                scope,
                ch.map(|v| v.added),
                ch.map(|v| v.removed),
                ch.map(|v| v.resized),
                ch.map(|v| v.delta)
            ],
        )?;
        if let Some(content) = ch.and_then(|c| c.same_size.as_ref()) {
            publication.execute(
                "INSERT INTO same_size_deltas(id,changed,unverified) VALUES(?,?,?)",
                params![id, content.changed, content.unverified],
            )?;
        }
        publication.execute(
            "INSERT INTO scan_reuse VALUES(?,?,?)",
            params![id, summary.usn_checked, summary.reused],
        )?;
        publication.execute("UPDATE scans SET status=?,files=?,bytes=?,allocated=?,excluded=?,links=?,offline=?,errors=? WHERE id=?",params![summary.status,summary.files,summary.bytes,summary.allocated,summary.excluded,summary.links,summary.offline,summary.errors,id])?;
        grant.check_root()?;
        publication.commit()?;
        Ok(summary)
    })();
    if let Err(err) = &result {
        c.execute(
            "UPDATE scans SET status=? WHERE id=?",
            params![
                if grant.active() {
                    if err
                        .downcast_ref::<io::Error>()
                        .and_then(io::Error::raw_os_error)
                        .is_some_and(|e| {
                            matches!(e, 15 | 21 | 53 | 55 | 64 | 67 | 1110 | 1112 | 1167 | 4350)
                        })
                    {
                        "offline"
                    } else {
                        "interrupted"
                    }
                } else {
                    "cancelled"
                },
                id
            ],
        )?;
    }
    result
}
#[test]
fn switched_volume_root_fails_before_worker_start() -> Result<()> {
    let state = tempfile::tempdir()?;
    let original = tempfile::tempdir()?;
    let replacement = tempfile::tempdir()?;
    let mut grant = Grant::local(original.path(), &[], true)?;
    let (_, total, free) = grant.capacity()?;
    assert!(free <= total && total > 0);
    // Simulate the same name now resolving to a different directory object.
    grant.root = fs::canonicalize(replacement.path())?;
    assert!(grant.capacity().is_err());
    let image = Image {
        path: PathBuf::new(),
        digest: [0; 32],
    };
    assert!(scan(state.path(), &image, &grant, |_| panic!("worker started")).is_err());
    crate::recover(state.path())?;
    let h = crate::history(state.path())?;
    assert_eq!(h[0].status, "offline");
    assert!(h[0].change.is_none());
    Ok(())
}

#[test]
#[ignore = "uses two physical drive letters and real isolated Worker"]
fn vault_cross_drive_reopen() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir_in(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .canonicalize()?,
    )?;
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug/WuMode-File-Worker.exe")
        .canonicalize()?;
    let image = Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    for root in [a.path(), b.path()] {
        fs::write(root.join("empty"), b"")?;
        fs::write(root.join("copy.txt"), b"same")?;
        fs::write(root.join("sample.gguf"), vec![5; 1048576])?;
        fs::write(root.join("flow.json"), b"{}")?;
    }
    let roots = || -> Result<Vec<Grant>> {
        Ok(vec![
            Grant::local(a.path(), &[], true)?,
            Grant::local(b.path(), &[], true)?,
        ])
    };
    let plan = Grant::combine(roots()?, 1)?;
    assert_ne!(plan.capacity()?.0, plan.extra[0].capacity()?.0);
    let first = scan(dir, &image, &plan, |_| {})?;
    assert_eq!((first.files, first.errors), (8, 0));
    let dup = |id| crate::history_page(dir, id, "", 0, false, Some(0));
    let rows = dup(first.id)?;
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].path, rows[1].path);
    assert_eq!(rows[0].group_id, rows[1].group_id);
    assert!(rows[0].group_id.is_some());
    let second = scan(dir, &image, &Grant::combine(roots()?, 0)?, |_| {})?;
    assert_eq!(dup(second.id)?.len(), 6);
    crate::recover(dir)?;
    let history = crate::history(dir)?;
    assert_eq!(history.len(), 2);
    assert!(history[1].available);
    assert!(history[1].content_check);
    assert_eq!(history[1].ranges.len(), 2);
    assert_eq!(dup(first.id)?.len(), 2);
    assert!(crate::store::published(dir, first.id, |_| Ok(())).is_err());
    for minimum in [4, 16, 64, 100, 512] {
        let next = scan(dir, &image, &Grant::combine(roots()?, minimum)?, |_| {})?;
        assert!(dup(next.id)?.is_empty());
    }
    for models in [true, false] {
        let mut grants = roots()?;
        let single = grants.remove(0).collection(models);
        let scan = scan(dir, &image, &single, |_| {})?;
        assert_eq!(scan.files, 1);
    }
    Ok(())
}
