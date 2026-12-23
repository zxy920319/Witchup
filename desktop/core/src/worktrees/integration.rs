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
pub(super) fn rebuildable(tree: &Path, main: &Path, status: &str) -> bool {
    let mut budget = 200000;
    let mut bytes = 2 * 1024 * 1024 * 1024u64;
    status.split_terminator('\0').all(|line| {
        let Some(rel) = line.strip_prefix("!! ").and_then(|v| v.strip_suffix('/')) else {
            return false;
        };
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
        let (manifest, locks): (&str, &[&str]) = match path.file_name().and_then(|n| n.to_str()) {
            Some("node_modules") => (
                "package.json",
                &[
                    "package-lock.json",
                    "pnpm-lock.yaml",
                    "yarn.lock",
                    "bun.lock",
                ],
            ),
            Some(".venv") => ("pyproject.toml", &["uv.lock", "poetry.lock"]),
            _ => return false,
        };
        let tracked = |name: &str| {
            let f = parent.join(name);
            let Some(name) = f.to_str() else {
                return false;
            };
            git(
                tree,
                &[
                    "--literal-pathspecs",
                    "ls-files",
                    "--error-unmatch",
                    "--",
                    name,
                ],
            )
            .is_ok()
                && same_files(&tree.join(&f), &main.join(&f), &mut 4, &mut 67108864).is_some()
        };
        tracked(manifest)
            && locks.iter().any(|name| tracked(name))
            && crate::scan::local_directory(&main.join(path)).is_ok()
            && crate::scan::local_directory(&tree.join(path)).is_ok()
            && same_files(&tree.join(path), &main.join(path), &mut budget, &mut bytes).is_some()
    })
}
