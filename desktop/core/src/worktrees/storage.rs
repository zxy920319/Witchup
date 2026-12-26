//! Measurements are informational. Only the normal, revalidated workspace
//! actions can remove files. A review category is never a cleanup capability.
use super::*;

pub(super) const UNITY: &str = "Unity 着色器缓存";
pub(super) const WEB: &str = "Webpack 构建缓存";
pub(super) const TRITON: &str = "Triton 编译缓存";
pub(super) fn opt_in(k: &str) -> bool {
    matches!(k, UNITY | WEB | TRITON)
}
fn plain(p: &Path) -> bool {
    p.parent()
        .is_some_and(|parent| crate::scan::local_directory(parent).is_ok())
        && fs::symlink_metadata(p)
            .is_ok_and(|m| m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
}
pub(super) fn generated(p: &Path, repo: &Path) -> Option<&'static str> {
    let parent = p.parent()?;
    match name(p) {
        "ShaderCache" if name(parent) == "Library" => {
            let root = parent.parent()?;
            (root.starts_with(repo)
                && plain(&root.join("ProjectSettings/ProjectVersion.txt"))
                && plain(&root.join("Packages/packages-lock.json"))
                && !root.join("Temp/UnityLockfile").try_exists().unwrap_or(true))
            .then_some(UNITY)
        }
        "webpack"
            if name(parent) == "cache" && parent.parent().is_some_and(|p| name(p) == ".next") =>
        {
            let root = parent.parent()?.parent()?;
            (root.starts_with(repo)
                && plain(&root.join("package.json"))
                && ["package-lock.json", "yarn.lock", "pnpm-lock.yaml"]
                    .iter()
                    .any(|k| plain(&root.join(k))))
            .then_some(WEB)
        }
        "cache" if name(parent) == ".triton" && parent.parent()?.starts_with(repo) => Some(TRITON),
        _ => None,
    }
}
pub(super) fn proven(k: &str, p: &Path, inv: &Inventory) -> bool {
    let mut marker = false;
    let mut groups = BTreeSet::new();
    let mut marked = BTreeSet::new();
    for f in &inv.files {
        let n = name(f);
        let valid = match k {
            UNITY => n
                .strip_suffix(".bin")
                .is_some_and(|s| s.len() >= 16 && s.bytes().all(|c| c.is_ascii_hexdigit())),
            WEB => [".pack", ".pack.gz", ".pack.br"].iter().any(|suffix| {
                n.strip_suffix(suffix).is_some_and(|id| {
                    marker |= id == "index";
                    groups.insert(f.parent());
                    if id == "index" {
                        marked.insert(f.parent());
                    }
                    id == "index" || !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit())
                })
            }),
            TRITON => {
                let Some(dir) = f.parent() else { return false };
                let id = name(dir);
                let group = n.starts_with("__grp__") && n.ends_with(".json");
                marker |= group;
                groups.insert(f.parent());
                if group {
                    marked.insert(f.parent());
                }
                dir.parent() == Some(p)
                    && id.len() >= 32
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    && (group
                        || matches!(
                            f.extension().and_then(|v| v.to_str()),
                            Some("cubin" | "ptx" | "ttir" | "ttgir" | "llir")
                        ))
            }
            _ => false,
        };
        if !valid {
            return false;
        }
    }
    !inv.files.is_empty() && (k == UNITY || marker && groups == marked)
}

const VM: &str = "虚拟磁盘 · 单独审查";
const CONTAINER: &str = "容器存储 · 单独审查";
const TEST: &str = "测试证据与镜像";
const PACK: &str = "已有归档";
const RUNTIME: &str = "模型与运行时文件";
const INSTALL: &str = "安装包与发布产物";
pub(in crate::worktrees::patrol) fn review_kind(p: &Path) -> Option<&'static str> {
    let n = name(p).to_ascii_lowercase();
    let ext = n.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if matches!(
        n.as_str(),
        "id_rsa"
            | "id_ed25519"
            | ".env"
            | ".npmrc"
            | ".pypirc"
            | "credentials"
            | "credentials.json"
    ) || n.starts_with(".env.")
        || matches!(
            ext,
            "pem" | "pfx" | "p12" | "key" | "jks" | "keystore" | "kdbx"
        )
    {
        return Some("密钥与凭据");
    }
    if matches!(ext, "patch" | "diff" | "rej") {
        return Some("补丁");
    }
    if matches!(
        ext,
        "db" | "db3"
            | "sqlite"
            | "sqlite3"
            | "sql"
            | "mdb"
            | "db-wal"
            | "db-shm"
            | "sqlite-wal"
            | "sqlite-shm"
    ) {
        return Some("数据库");
    }
    if n == "docker_data.vhdx"
        || n == "docker.raw"
        || matches!(ext, "tar" | "vhdx" | "raw")
            && (n.contains("docker")
                || p.ancestors()
                    .any(|a| matches!(name(a), "docker" | "Docker" | "containers")))
    {
        return Some(CONTAINER);
    }
    if matches!(
        ext,
        "vdi" | "vmdk" | "vhd" | "vhdx" | "qcow" | "qcow2" | "vmsn" | "avhdx"
    ) {
        return Some(VM);
    }
    if matches!(
        ext,
        "gguf" | "safetensors" | "onnx" | "ckpt" | "pt" | "pth" | "tflite"
    ) {
        return Some(RUNTIME);
    }
    if matches!(ext, "trx" | "har" | "webm" | "iso" | "img")
        || matches!(n.as_str(), "junit.xml" | "trace.zip" | "lcov.info")
        || matches!(
            ext,
            "png" | "jpg" | "mp4" | "json" | "zip" | "xml" | "html" | "log"
        ) && p.ancestors().skip(1).any(|a| {
            matches!(
                name(a),
                "test-results"
                    | "playwright-report"
                    | "screenshots"
                    | "__snapshots__"
                    | "evidence"
                    | "test-artifacts"
            )
        })
    {
        return Some(TEST);
    }
    // A compiler binary at the root of a Cargo profile is not an installer.
    // Whether it is rebuildable still depends on the existing output proof.
    if ext == "exe"
        && !n.contains("setup")
        && !n.contains("install")
        && p.parent().is_some_and(|parent| {
            matches!(name(parent), "debug" | "release")
                && parent.parent().is_some_and(|t| name(t) == "target")
        })
    {
        return None;
    }
    if matches!(
        ext,
        "msi"
            | "msix"
            | "dmg"
            | "appimage"
            | "apk"
            | "exe"
            | "asar"
            | "aab"
            | "deb"
            | "rpm"
            | "nupkg"
    ) {
        return Some(INSTALL);
    }
    if matches!(ext, "zip" | "7z" | "rar" | "tar" | "tgz" | "zst" | "xz") || n.ends_with(".tar.gz")
    {
        return Some(PACK);
    }
    None
}
fn category(p: &Path, fallback: &'static str) -> &'static str {
    let Some(k) = review_kind(p) else {
        return fallback;
    };
    if matches!(k, INSTALL | PACK) {
        if p.ancestors()
            .any(|a| matches!(name(a), "src-tauri" | "bundle"))
        {
            return "Tauri 安装包与发布产物";
        }
        if p.extension().is_some_and(|s| s == "asar")
            || name(p).to_ascii_lowercase().contains("electron")
            || p.ancestors()
                .any(|a| matches!(name(a), "win-unpacked" | "electron" | "electron-builder"))
        {
            return "Electron 安装包与发布产物";
        }
    }
    k
}
#[derive(Default, Serialize)]
struct Amount {
    files: u64,
    logical: u64,
    allocated: u64,
    shared: u64,
    example: String,
}
#[derive(Default)]
pub(super) struct Index {
    by_drive: BTreeMap<String, BTreeMap<&'static str, Amount>>,
    aliases: BTreeSet<[u32; 3]>,
    pub(super) partial: bool,
}
fn drive(p: &Path) -> String {
    display(p)
        .split('\\')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase()
}
impl Index {
    pub(super) fn observe(
        &mut self,
        p: &Path,
        k: &'static str,
        id: [u32; 3],
        logical: u64,
        allocated: u64,
        shared: bool,
    ) {
        let key = category(p, k);
        let v = self
            .by_drive
            .entry(drive(p))
            .or_default()
            .entry(key)
            .or_default();
        v.files += 1;
        v.logical += logical;
        if v.example.is_empty() {
            v.example = display(p)
        }
        if !shared || self.aliases.insert(id) {
            v.allocated += allocated;
            if shared {
                v.shared += allocated
            }
        }
    }
    pub(super) fn standalone(&mut self, p: &Path) {
        let Some(k) = review_kind(p) else { return };
        let mut measure = || -> crate::Result<_> {
            let h = file(p, false)?;
            let info = crate::scan::standard(&h)?;
            self.observe(
                p,
                k,
                identity(&h)?,
                info.EndOfFile.try_into()?,
                info.AllocationSize.try_into()?,
                info.NumberOfLinks > 1,
            );
            Ok(())
        };
        if measure().is_err() {
            self.partial = true
        }
    }
    pub(super) fn snapshot(&self, rows: &[Value]) -> Value {
        let mut volumes = vec![];
        for (drive_name, categories) in &self.by_drive {
            let logical = categories.values().map(|x| x.logical).sum::<u64>();
            let allocated = categories.values().map(|x| x.allocated).sum::<u64>();
            let shared = categories.values().map(|x| x.shared).sum::<u64>();
            let estimate = rows
                .iter()
                .filter(|v| {
                    v["eligible"] == true
                        && v["held"] != true
                        && v["protected"] != true
                        && v["pending"] != true
                        && v["path"]
                            .as_str()
                            .is_some_and(|p| drive(Path::new(p)) == *drive_name)
                })
                .filter_map(|v| v["facts"]["estimate"].as_u64())
                .sum::<u64>();
            volumes.push(json!({"drive":drive_name,"logical":logical,"allocated":allocated,"shared":shared,"estimate":estimate,"categories":categories}));
        }
        json!({"partial":self.partial,"volumes":volumes,"time":projects::now()})
    }
}
