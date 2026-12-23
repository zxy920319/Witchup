use super::*;
use std::os::windows::fs::MetadataExt;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

// Never infer a rewrite from matching final files alone. Compare complete raw
// deltas (modes, paths and full before/after blob IDs), without rename heuristics.
fn delta(dir: &Path, a: &str, b: &str) -> R<String> {
    git(
        dir,
        &[
            "diff-tree",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "-r",
            "--raw",
            "--no-abbrev",
            "-z",
            a,
            b,
            "--",
        ],
    )
}
pub(super) fn rewrite(
    repo: &Path,
    tree: &Path,
    branch: &str,
    base: &str,
    head: &str,
    tip: &str,
) -> R<Option<&'static str>> {
    let log = |d: &Path, name: &str| git(d, &["reflog", "show", "-1", "--format=%H%x09%gs", name]);
    let source = log(tree, "HEAD")?;
    if !source.starts_with(&format!("{head}\tcommit: ")) || source != log(repo, branch)? {
        return Ok(None);
    }
    let series = |end: &str| {
        git(
            repo,
            &[
                "log",
                "--first-parent",
                "-129",
                "--format=%H%x09%P%x09%at%x09%ae%x09%s",
                &format!("{base}..{end}"),
            ],
        )
    };
    let original = series(head)?;
    let landed = series(tip)?;
    let rows = |s: &str| {
        s.lines()
            .map(|l| l.splitn(3, '\t').map(str::to_owned).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    let a = rows(&original);
    let b = rows(&landed);
    if a.is_empty()
        || a.len() > 128
        || a.iter().chain(&b).any(|r| r.len() != 3)
        || a.iter().any(|r| r[1].contains(' '))
        || a.last().unwrap()[1] != base
    {
        return Ok(None);
    }
    let whole = delta(repo, base, head)?;
    if whole.is_empty() {
        return Ok(None);
    }
    let mut matched = None;
    for (i, c) in b.iter().take(128).enumerate() {
        if c[1].contains(' ') {
            continue;
        }
        let sequence = b.get(i..i + a.len());
        let rebased = sequence.is_some_and(|seq| {
            seq.iter()
                .zip(&a)
                .all(|(x, y)| !x[1].contains(' ') && x[2] == y[2])
        });
        if rebased {
            let mut exact = true;
            for (x, y) in sequence.unwrap().iter().zip(&a) {
                if delta(repo, &x[1], &x[0])? != delta(repo, &y[1], &y[0])? {
                    exact = false;
                    break;
                }
            }
            if exact {
                if matched.is_some() {
                    return Ok(None);
                }
                matched = Some("replayed-commits");
                continue;
            }
        }
        // One non-merge commit containing the entire ordered series' end result.
        if a.len() > 1 && delta(repo, &c[1], &c[0])? == whole {
            if matched.is_some() {
                return Ok(None);
            }
            matched = Some("squashed-delta");
        }
    }
    Ok(matched)
}

fn same_files(src: &Path, backup: &Path, budget: &mut usize, bytes: &mut u64) -> Option<()> {
    let a = fs::symlink_metadata(src).ok()?;
    let b = fs::symlink_metadata(backup).ok()?;
    if (a.file_attributes() | b.file_attributes()) & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || a.is_dir() != b.is_dir()
    {
        return None;
    }
    *budget = budget.checked_sub(1)?;
    if a.is_dir() {
        for e in fs::read_dir(src).ok()? {
            let e = e.ok()?;
            if e.file_name().eq_ignore_ascii_case(".git") {
                return None;
            }
            same_files(&e.path(), &backup.join(e.file_name()), budget, bytes)?;
        }
    } else {
        *bytes = bytes.checked_sub(a.len())?;
        if a.len() != b.len()
            || a.len() > 64 * 1024 * 1024
            || fs::read(src).ok()? != fs::read(backup).ok()?
        {
            return None;
        }
    }
    Some(())
}

// Only accept whole ignored output roots of tracked projects. Never infer
// ownership from a filename extension, or from a "dist" ancestor alone.
fn output(tree: &Path, main: &Path, rel: &str) -> bool {
    let path = Path::new(rel);
    if path
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    let root = tree.join(path);
    if crate::scan::local_directory(&root).is_err()
        || !git(tree, &["--literal-pathspecs", "ls-files", "-z", "--", rel])
            .is_ok_and(|s| s.is_empty())
    {
        return false;
    }
    let tracked = |name: &str| {
        let f = parent.join(name);
        let Some(n) = f.to_str() else { return false };
        git(
            tree,
            &[
                "--literal-pathspecs",
                "ls-files",
                "--error-unmatch",
                "--",
                n,
            ],
        )
        .is_ok()
            && git(
                tree,
                &[
                    "--literal-pathspecs",
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--",
                    n,
                ],
            )
            .is_ok_and(|s| s.is_empty())
            && tree.join(f).is_file()
    };
    let kind = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let marker = match kind {
        "target" => {
            tracked("Cargo.toml")
                && (root.join(".rustc_info.json").is_file() || root.join("CACHEDIR.TAG").is_file())
        }
        "dist" => {
            tracked("package.json")
                && fs::read(tree.join(parent).join("package.json"))
                    .ok()
                    .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
                    .is_some_and(|v| {
                        v["scripts"]["build"]
                            .as_str()
                            .is_some_and(|s| !s.trim().is_empty())
                    })
        }
        "node_modules" => {
            tracked("package.json")
                && [
                    "package-lock.json",
                    "pnpm-lock.yaml",
                    "yarn.lock",
                    "bun.lock",
                ]
                .iter()
                .any(|n| tracked(n))
        }
        ".venv" => {
            tracked("pyproject.toml") && ["uv.lock", "poetry.lock"].iter().any(|n| tracked(n))
        }
        _ => false,
    };
    if !marker {
        return false;
    }
    if matches!(kind, "node_modules" | ".venv")
        && crate::scan::local_directory(&main.join(path)).is_ok()
        && same_files(&root, &main.join(path), &mut 200000, &mut 2147483648).is_some()
    {
        return true;
    }
    if kind == ".venv" {
        return false;
    }
    fn check(dir: &Path, base: &Path, kind: &str, budget: &mut usize) -> Option<()> {
        for e in fs::read_dir(dir).ok()? {
            *budget = budget.checked_sub(1)?;
            let e = e.ok()?;
            let p = e.path();
            let m = fs::symlink_metadata(&p).ok()?;
            let name = e.file_name().to_str()?.to_ascii_lowercase();
            if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                || name == ".git"
                || name.starts_with(".env")
                || name.ends_with(".env")
                || name.ends_with(".pem")
                || name.ends_with(".key")
            {
                return None;
            }
            if kind == "node_modules" && dir == base {
                if m.is_dir() {
                    if name != ".bin" && !name.starts_with('@') && !p.join("package.json").is_file()
                    {
                        return None;
                    }
                } else if name != ".package-lock.json" && name != ".modules.yaml" {
                    return None;
                }
            }
            if kind == "node_modules"
                && dir.parent() == Some(base)
                && dir.file_name()?.to_str()?.starts_with('@')
                && !p.join("package.json").is_file()
            {
                return None;
            }
            if kind == "target"
                && dir == base
                && !matches!(
                    name.as_str(),
                    "debug"
                        | "release"
                        | "tmp"
                        | ".rustc_info.json"
                        | "cachedir.tag"
                        | ".cargo-lock"
                )
            {
                return None;
            }
            if m.is_dir() {
                check(&p, base, kind, budget)?
            } else if kind != "node_modules" {
                let ext = p
                    .extension()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    ext.as_str(),
                    "py" | "md"
                        | "blend"
                        | "fbx"
                        | "psd"
                        | "docx"
                        | "xlsx"
                        | "zip"
                        | "sh"
                        | "ps1"
                        | "bat"
                        | "ipynb"
                        | "sqlite"
                        | "db"
                ) {
                    return None;
                }
                if kind == "dist"
                    && !matches!(
                        ext.as_str(),
                        "js" | "css" | "html" | "map" | "mjs" | "wasm" | "woff" | "woff2" | "json"
                    )
                {
                    return None;
                }
                if kind == "target"
                    && !matches!(
                        ext.as_str(),
                        "exe"
                            | "dll"
                            | "lib"
                            | "exp"
                            | "d"
                            | "rlib"
                            | "pdb"
                            | "rmeta"
                            | "obj"
                            | "o"
                            | "a"
                            | "bin"
                            | "json"
                            | "timestamp"
                            | "lock"
                            | "tag"
                            | "so"
                            | "wasm"
                            | "rs"
                            | "rgu"
                            | "bc"
                            | "def"
                            | "res"
                            | "manifest"
                            | ""
                    )
                    && !p
                        .strip_prefix(base)
                        .ok()?
                        .components()
                        .any(|s| s.as_os_str() == ".fingerprint")
                {
                    return None;
                }
            }
        }
        Some(())
    }
    check(&root, &root, kind, &mut 200000).is_some()
}
pub(super) fn outputs(tree: &Path, main: &Path, status: &str) -> Vec<String> {
    status
        .split_terminator('\0')
        .filter_map(|line| {
            let rel = line.strip_prefix("!! ")?.strip_suffix('/')?;
            output(tree, main, rel).then(|| rel.to_owned())
        })
        .collect()
}
