//! Classify published file metadata. This never enumerates the live filesystem.
use crate::{Result, store};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Default, Serialize, Debug)]
pub struct Group {
    pub relative: String,
    pub kind: &'static str,
    pub path: String,
    pub files: u64,
    pub bytes: u64,
    pub small: u64,
    pub models: u64,
    pub flows: u64,
    pub marker: &'static str,
}
#[derive(Serialize)]
pub struct Catalog {
    pub groups: Vec<Group>,
    pub omitted: u64,
    pub problems: Vec<(String, String)>,
}

fn root_for(ranges: &[String], relative: &str) -> Option<PathBuf> {
    let (root, tail) = if ranges.len() == 1 {
        (ranges[0].as_str(), relative)
    } else {
        let (key, tail) = relative.split_once('\\').unwrap_or((relative, ""));
        let root = ranges.iter().find_map(|s| {
            s.split_once(" · ")
                .filter(|(k, _)| *k == key)
                .map(|(_, r)| r)
        })?;
        (root, tail)
    };
    if tail.contains([':', '/', '\0']) || tail.split('\\').any(|p| matches!(p, "." | "..")) {
        return None;
    }
    let path = Path::new(root).join(tail);
    path.is_absolute().then_some(path)
}

pub fn catalog(dir: &Path, id: i64) -> Result<Catalog> {
    let ranges = store::ranges(dir, id)?;
    store::browse(dir, id, true, |tx| {
        let mut problems = Vec::new();
        let mut errors=tx.prepare("SELECT parent,name,kind FROM discovery_markers WHERE run=? AND kind LIKE '!%' LIMIT 100")?;
        let mut failed = errors.query([id])?;
        while let Some(row) = failed.next()? {
            let parent: String = row.get(0)?;
            let name: String = row.get(1)?;
            let reason: String = row.get(2)?;
            if let Some(base) = root_for(&ranges, &parent) {
                problems.push((
                    base.join(name).display().to_string(),
                    reason[1..].to_string(),
                ))
            }
        }
        let mut projects = HashSet::new();
        let mut markers=tx.prepare("SELECT path FROM entries WHERE run=? AND (path LIKE '%package.json' OR path LIKE '%Cargo.toml' OR path LIKE '%pyproject.toml' OR path LIKE '%go.mod' OR path LIKE '%.gitignore' OR path LIKE '%CMakeLists.txt' OR path LIKE '%pom.xml' OR path LIKE '%.sln') LIMIT 50001")?;
        let mut rows = markers.query([id])?;
        let mut omitted = 0;
        while let Some(row) = rows.next()? {
            let p: String = row.get(0)?;
            let (base, file) = p.rsplit_once('\\').unwrap_or(("", &p));
            if !base.split('\\').any(|part| {
                dependency(&part.to_ascii_lowercase())
                    || matches!(
                        part.to_ascii_lowercase().as_str(),
                        "windows" | "system32" | "syswow64" | "winsxs" | "target" | ".git" | "dist"
                    )
            }) && (matches!(
                file.to_ascii_lowercase().as_str(),
                "package.json"
                    | "cargo.toml"
                    | "pyproject.toml"
                    | "go.mod"
                    | ".gitignore"
                    | "cmakelists.txt"
                    | "pom.xml"
            ) || file.ends_with(".sln"))
            {
                projects.insert(base.to_owned());
            }
        }
        let mut groups = HashMap::<(&str, String), Group>::new();
        let mut m =
            tx.prepare("SELECT parent,name,kind FROM discovery_markers WHERE run=? AND kind NOT LIKE '!%' LIMIT 16001")?;
        let mut found = m.query([id])?;
        while let Some(row) = found.next()? {
            if groups.len() >= 16000 {
                omitted += 1;
                break;
            }
            let parent: String = row.get(0)?;
            let name: String = row.get(1)?;
            let (kind, path, marker) = match row.get_ref(2)?.as_str()? {
                "Git 仓库" => ("projects", parent, "Git 仓库"),
                "Git 工作树或子模块" => ("projects", parent, "Git 工作树或子模块"),
                _ => (
                    "agents",
                    Path::new(&parent).join(name).to_string_lossy().to_string(),
                    "受保护的工具目录",
                ),
            };
            if kind == "projects" {
                projects.insert(path.clone());
            }
            groups.insert(
                (kind, path.clone()),
                Group {
                    kind,
                    path,
                    marker,
                    ..Default::default()
                },
            );
        }
        let mut q =
            tx.prepare("SELECT path,bytes,category FROM entries WHERE run=? ORDER BY path")?;
        let mut cursor = q.query([id])?;
        while let Some(row) = cursor.next()? {
            let p: &str = row.get_ref(0)?.as_str()?;
            let bytes: u64 = row.get(1)?;
            let category = row.get_ref(2)?.as_str()?;
            let (parent, file) = p.rsplit_once('\\').unwrap_or(("", p));
            let mut path = parent;
            loop {
                if projects.contains(path) {
                    add(
                        &mut groups,
                        &mut omitted,
                        ("projects", path, "项目标记"),
                        bytes,
                        false,
                        false,
                    );
                    break;
                }
                if path.is_empty() {
                    break;
                }
                path = path.rsplit_once('\\').map_or("", |x| x.0);
            }
            let model = category.starts_with("model");
            let mut flow = false;
            let mut start = 0;
            let mut hit = None;
            let mut github = false;
            for name in parent.split('\\') {
                let end = start + name.len();
                let lower = name.to_ascii_lowercase();
                let tag = match lower.as_str() {
                    "skills" | "plugins" | "extensions"
                        if !parent.split('\\').any(|p| {
                            matches!(
                                p.to_ascii_lowercase().as_str(),
                                "node_modules"
                                    | "examples"
                                    | "samples"
                                    | "testdata"
                                    | "fixtures"
                                    | "xplugin"
                                    | "target"
                                    | "dist"
                            )
                        }) =>
                    {
                        let rest = parent.get(end + 1..).unwrap_or("");
                        let child = rest.split('\\').next().unwrap_or("");
                        let end = if child.is_empty() {
                            end
                        } else {
                            end + 1 + child.len()
                        };
                        Some((
                            if lower == "skills" {
                                "skills"
                            } else {
                                "plugins"
                            },
                            &parent[..end],
                            "候选目录",
                        ))
                    }
                    "workflows" | "workflow" if !github => {
                        flow = file.to_ascii_lowercase().ends_with(".json");
                        Some(("models", &parent[..end], "工作流"))
                    }
                    "output" | "input" if parent.to_ascii_lowercase().contains("comfyui") => {
                        Some(("models", &parent[..end], "素材与生成结果"))
                    }
                    "models" | "checkpoints" | "loras" | "vae" | "embeddings" => {
                        Some(("models", &parent[..end], "模型目录"))
                    }
                    "codex" | "claude" | "opencode" | "hermes"
                        if parent
                            .get(end + 1..)
                            .and_then(|s| s.split('\\').next())
                            .is_some_and(|s| {
                                matches!(
                                    s,
                                    "worktrees" | "sessions" | "skills" | "plugins" | "agents"
                                )
                            }) =>
                    {
                        Some(("agents", &parent[..end], "工具数据"))
                    }
                    ".agents" | ".cursor" | ".windsurf" | ".hermes" | ".cline" | ".roo"
                    | ".aider" | ".continue" | ".kiro" | ".qwen" | ".trae" | ".kilo"
                    | ".copilot" | ".openclaw" | ".claude" | ".codex" | ".gemini" | ".opencode"
                    | ".dsh" | ".antigravity" | ".ollama" | ".lmstudio" | ".cache-huggingface" => {
                        Some(("agents", &parent[..end], "工具目录"))
                    }
                    "target" | "dist" | ".next" | ".nuxt" | ".turbo"
                        if path.len() > 0 && projects.contains(path) =>
                    {
                        Some(("cache", &parent[..end], "构建产物"))
                    }
                    "npm-cache" | "_cacache" | "pnpm-store" | ".pnpm-store" | "__pycache__"
                    | ".pytest_cache" | ".ruff_cache" | ".gradle" | "huggingface" => {
                        Some(("cache", &parent[..end], "缓存候选"))
                    }
                    "store"
                        if start > 0
                            && parent[..start - 1]
                                .rsplit(char::from(92))
                                .next()
                                .is_some_and(|p| p.eq_ignore_ascii_case("pnpm")) =>
                    {
                        Some(("cache", &parent[..end], "工具缓存"))
                    }
                    "cache" | "caches"
                        if start > 0
                            && matches!(
                                parent[..start - 1]
                                    .rsplit('\\')
                                    .next()
                                    .unwrap_or("")
                                    .to_ascii_lowercase()
                                    .as_str(),
                                "pip" | "uv" | "npm" | "pnpm" | "yarn" | "cargo"
                            ) =>
                    {
                        Some(("cache", &parent[..end], "工具缓存"))
                    }
                    _ if dependency(name) => Some(("cache", &parent[..end], "依赖目录")),
                    _ => None,
                };
                if let Some(t) = tag {
                    hit = Some(t);
                    if matches!(t.0, "skills" | "plugins" | "cache") {
                        break;
                    }
                }
                github = lower == ".github";
                start = end + 1;
            }
            if model && !matches!(hit, Some(("models", _, _))) {
                hit = Some(("models", parent, "模型文件"))
            }
            if matches!(
                file.to_ascii_lowercase().as_str(),
                "mcp.json" | ".mcp.json" | "mcp_servers.json" | "mcp_config.json"
            ) {
                hit = Some(("mcp", parent, "配置文件"))
            }
            if file.eq_ignore_ascii_case("skill.md") && !matches!(hit, Some(("skills", _, _))) {
                hit = Some(("skills", parent, "技能说明"))
            }
            if let Some(tag) = hit {
                add(&mut groups, &mut omitted, tag, bytes, model, flow)
            }
            let prefix = parent
                .split('\\')
                .take(if ranges.len() > 1 { 3 } else { 2 })
                .collect::<Vec<_>>()
                .join("\\");
            add(
                &mut groups,
                &mut omitted,
                ("folders", &prefix, "目录分组"),
                bytes,
                false,
                false,
            );
        }
        let mut groups = groups.into_values().collect::<Vec<_>>();
        for item in &mut groups {
            item.relative = item.path.clone();
            if let Some(p) = root_for(&ranges, &item.path) {
                item.path = p.to_string_lossy().to_string()
            }
        }
        groups.sort_by(|a, b| {
            b.bytes
                .cmp(&a.bytes)
                .then(a.path.cmp(&b.path))
                .then(a.kind.cmp(b.kind))
        });
        Ok(Catalog {
            groups,
            omitted,
            problems,
        })
    })
}
pub fn contents(
    dir: &Path,
    id: i64,
    group: &Group,
    offset: u32,
) -> Result<Vec<(String, u64, String)>> {
    let ranges = store::ranges(dir, id)?;
    let mut prefix = None;
    for range in &ranges {
        let (key, root) = if ranges.len() == 1 {
            ("", range.as_str())
        } else {
            range.split_once(" · ").ok_or("range")?
        };
        if let Ok(rel) = Path::new(&group.path).strip_prefix(root) {
            let mut raw = Path::new(key).join(rel).display().to_string();
            if !raw.is_empty() && !raw.ends_with('\\') {
                raw.push('\\')
            }
            prefix = Some(raw);
            break;
        }
    }
    let prefix = prefix.ok_or("outside scan")?;
    store::browse(dir, id, true, |tx| {
        let mut q=tx.prepare("SELECT path,bytes,category FROM entries WHERE run=? AND substr(path,1,length(?2))=?2 ORDER BY bytes DESC,path LIMIT 41 OFFSET ?3")?;
        let mut rows = q.query(rusqlite::params![id, prefix, offset])?;
        let mut result = vec![];
        while let Some(row) = rows.next()? {
            let p: &str = row.get_ref(0)?.as_str()?;
            let path = p.strip_prefix(&prefix).ok_or("outside scope")?;
            let category = row.get_ref(2)?.as_str()?;
            let lower = p.to_lowercase();
            let kind = if category == "protected" {
                "受保护"
            } else if lower
                .split('\\')
                .any(|s| matches!(s, "node_modules" | ".venv" | "vendor"))
            {
                "项目依赖"
            } else if lower
                .split('\\')
                .any(|s| matches!(s, "target" | "dist" | ".next" | ".nuxt"))
            {
                "构建产物候选"
            } else if lower.split('\\').any(|s| matches!(s, "loras" | "lora")) {
                "LoRA"
            } else if lower.split('\\').any(|s| s == "vae") {
                "VAE"
            } else if lower.ends_with(".gguf") {
                "GGUF"
            } else if lower.ends_with(".safetensors") || category.starts_with("model") {
                "模型"
            } else if lower.ends_with(".json") && lower.contains("workflow") && !lower.contains(r"\.github\workflows\") {
                "工作流候选"
            } else if category == "temporary" {
                "临时文件候选"
            } else if lower.ends_with(".part")
                || lower.ends_with(".crdownload")
                || lower.ends_with(".incomplete")
            {
                "未完成下载"
            } else {
                "文件"
            };
            result.push((path.to_owned(), row.get(1)?, kind.to_owned()));
        }
        Ok(result)
    })
}
fn dependency(s: &str) -> bool {
    matches!(s, "node_modules" | ".venv" | "vendor" | ".pnpm")
}
fn add(
    groups: &mut HashMap<(&'static str, String), Group>,
    omitted: &mut u64,
    (kind, path, marker): (&'static str, &str, &'static str),
    bytes: u64,
    model: bool,
    flow: bool,
) {
    let key = (kind, path.to_owned());
    if groups.len() >= 16000 && !groups.contains_key(&key) {
        *omitted += 1;
        return;
    }
    let g = groups.entry(key).or_insert_with(|| Group {
        kind,
        path: path.to_owned(),
        marker,
        ..Default::default()
    });
    g.files += 1;
    g.bytes += bytes;
    g.small += u64::from(bytes < 65536);
    g.models += u64::from(model);
    g.flows += u64::from(flow);
}

#[test]
fn separates_volumes() {
    let paths = [r"C盘-1 · C:\".into(), r"D盘-2 · D:\dev".into()];
    assert_eq!(
        root_for(&paths, r"D盘-2\code").unwrap(),
        PathBuf::from(r"D:\dev\code")
    );
    assert!(root_for(&paths, r"C盘-1\..\private").is_none());
    assert!(root_for(&paths, r"D盘-1\code").is_none());
}

#[test]
fn classification_uses_real_scan_and_ignores_nested_dependencies() -> Result<()> {
    use crate::{Grant, Image};
    let state = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let base = root.path().join("demo");
    for name in [
        "Cargo.toml",
        "node_modules/demo/package.json",
        "Windows/System32/package.json",
        "skills/review/SKILL.md",
        "skills/review/readme",
        "ComfyUI/workflows/test.json",
        ".GitHub/Workflows/ci.yml",
        ".GitHub/Workflows/test.json",
        "models/example.gguf",
        "pip/Cache/x.bin",
        "mcp.json",
    ] {
        let p = base.join(name);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p, b"123")?;
    }
    std::fs::create_dir(base.join(".git"))?;
    std::fs::create_dir(base.join(".codex"))?;
    std::fs::write(base.join(".codex/private.txt"), "hidden")?;
    let private = base.join("personal");
    std::fs::create_dir(&private)?;
    std::fs::write(private.join("skip.txt"), "not included")?;
    let grant = Grant::inventory(root.path(), state.path(), &[private], false)?.quick()?;
    let summary = crate::scan(
        state.path(),
        &Image {
            path: PathBuf::new(),
            digest: [0; 32],
        },
        &grant,
        |_| {},
    )?;
    let c = catalog(state.path(), summary.id)?;
    assert_eq!(c.omitted, 0);
    let count = |kind: &str| {
        c.groups
            .iter()
            .filter(|g| g.kind == kind)
            .map(|g| g.files)
            .sum::<u64>()
    };
    assert_eq!(count("skills"), 2);
    assert_eq!(count("projects"), 11);
    assert_eq!(count("folders"), 11);
    assert_eq!(count("mcp"), 1);
    assert_eq!(count("models"), 2);
    assert_eq!(count("cache"), 2);
    assert_eq!(c.groups.iter().filter(|g| g.kind == "projects").count(), 1);
    let project = c.groups.iter().find(|g| g.kind == "projects").unwrap();
    assert_eq!(project.marker, "Git 仓库");
    let list = contents(state.path(), summary.id, project, 0)?;
    assert!(
        list.iter()
            .any(|(path, bytes, _)| path == "Cargo.toml" && *bytes == 3)
    );
    assert!(!list.iter().any(|(path, _, _)| path.contains("private.txt")));
    assert!(!list.iter().any(|(path, _, _)| path.contains("skip.txt")));
    assert!(list.iter().any(|(path, _, kind)| path.ends_with("Workflows\\test.json") && kind != "工作流候选"));
    assert_eq!(
        std::fs::canonicalize(&project.path)?,
        std::fs::canonicalize(&base)?
    );
    assert!(
        c.groups
            .iter()
            .any(|g| g.kind == "agents" && g.files == 0 && g.path.ends_with(".codex"))
    );
    assert!(catalog(state.path(), summary.id + 1).is_err());
    Ok(())
}

/// Use retained metadata only as a list of hints. Recheck registrations locally.
pub fn repository_hints(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut roots = HashSet::new();
    for scan in store::history(dir)?
        .into_iter()
        .filter(|s| s.available && !s.ranges.is_empty())
    {
        store::snapshot(dir, scan.id, true, |tx| {
            let mut stmt =
                tx.prepare("SELECT parent FROM discovery_markers WHERE run=? AND kind='Git 仓库'")?;
            for row in stmt.query_map([scan.id], |r| r.get::<_, String>(0))? {
                if let Some(path) = root_for(&scan.ranges, &row?) {
                    roots.insert(path);
                }
            }
            Ok(())
        })?;
    }
    let mut paths = roots.into_iter().collect::<Vec<_>>();
    paths.sort();
    Ok(paths)
}

/// Resolve only a published index entry. Pin local ancestors through Explorer handoff.
pub fn with_folder<T>(
    dir: &Path,
    id: i64,
    path: &str,
    folder: bool,
    show: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    if path.is_empty()
        || path.contains(['/', ':', '\0'])
        || path.split('\\').any(|p| matches!(p, "" | "." | ".."))
    {
        return Err("invalid entry".into());
    }
    let ranges = store::ranges(dir, id)?;
    let (source, key) = store::original(dir, id, path)?;
    store::snapshot(dir, source, true, |tx| {
        if folder && key.is_empty() {
            tx.query_row(
                "SELECT 1 FROM entries WHERE run=? LIMIT 1",
                [source],
                |_| Ok(()),
            )?;
        } else if folder {
            tx.query_row(
                "SELECT 1 FROM entries WHERE run=? AND path>=? AND path<? LIMIT 1",
                rusqlite::params![source, format!("{key}\\"), format!("{key}]")],
                |_| Ok(()),
            )?;
        } else {
            tx.query_row(
                "SELECT 1 FROM entries WHERE run=? AND path=?",
                rusqlite::params![source, key],
                |_| Ok(()),
            )?;
        }
        let resolved = root_for(&ranges, path).ok_or("unknown range")?;
        let target = if folder {
            resolved.as_path()
        } else {
            resolved.parent().ok_or("missing parent")?
        };
        open_local_folder(target, show)
    })
}
pub fn open_local_folder<T>(target: &Path, show: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    let _pins = crate::scan::local_directory(target)?;
    show(target)
}
