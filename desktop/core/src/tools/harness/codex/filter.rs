//! Host-owned, opt-in change to one pinned source file. There is no path,
//! patch, command or repository argument in this interface.
use super::{PREDICATE, Result, hash};
use crate::{
    coordinator::Baseline,
    scan::{links, open},
    tools::package::Pins,
};
use sha2::Digest;
use std::{
    fs::File,
    io::{Read, Seek, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    process::Command,
};
use windows_sys::Win32::Storage::FileSystem::*;

const TREE: &str = ".wumode/worktrees/056-codex";
const REF: &str = "refs/heads/codex/assistant-056-codex-turn";
const REMOTE: &str = "https://github.com/zxy920319/WuMode-Deck.git";
const LEGACY_REMOTE: &str = "https://github.com/zxy920319/Witchup.git";
const FILE: &str = "desktop/core/src/store.rs";
const OLD: &str = "if filter.len() > 512 {\n        return Err(\"filter too long\".into());";
use crate::review::checkout_identity as identity;
fn read(mut f: &File) -> Result<Vec<u8>> {
    f.rewind()?;
    let mut data = Vec::new();
    f.take(65537).read_to_end(&mut data)?;
    if data.len() > 65536 {
        return Err("unexpected file size".into());
    }
    Ok(data)
}
fn replacement(old: &[u8]) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(old)?;
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let needle = OLD.replace('\n', newline);
    if text.matches(&needle).count() != 1 {
        return Err("ambiguous preimage".into());
    }
    let new = format!("if {PREDICATE} {{{newline}        return Err(\"invalid filter\".into());");
    Ok(text.replacen(&needle, &new, 1).into_bytes())
}
pub(in crate::tools) struct Tree {
    _pins: Pins,
    _refs: Vec<File>,
    source: File,
    pub baseline: Baseline,
    pub checkout: std::path::PathBuf,
    pub main: std::path::PathBuf,
    pub change: Vec<u8>,
}
impl Tree {
    pub fn open(write: bool) -> Result<Self> {
        if !cfg!(debug_assertions) {
            return Err("local test builds only".into());
        }
        let base = crate::compat_option_env!("WUMODE_CODEX_BASE", "WITCHUP_CODEX_BASE").ok_or("no authorized source revision")?;
        if base.len() != 40 || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid head".into());
        }
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .ok_or("build root")?;
        Self::inspect_task(
            repo,
            base,
            crate::compat_option_env!("WUMODE_CODEX_SOURCE", "WITCHUP_CODEX_SOURCE"),
            write,
            crate::compat_option_env!("WUMODE_CODEX_TASK", "WITCHUP_CODEX_TASK"),
        )
    }
    fn inspect_task(
        repo: &Path,
        base: &str,
        expected: Option<&str>,
        write: bool,
        task: Option<&str>,
    ) -> Result<Self> {
        // Only a build-pinned task name can select a newly prepared checkout.
        // Never take a directory or a ref from an IPC request.
        let (root, reference, name) = match task {
            None => {
                let current = repo.join(TREE);
                let path = if current.exists() {
                    current
                } else {
                    repo.join(".witchup/worktrees/056-codex")
                };
                (path, REF.to_owned(), "056-codex")
            }
            Some(name) => {
                let id = name.strip_prefix("task-").ok_or("bad task")?;
                if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err("bad task".into());
                }
                (
                    {
                        let current = repo.join(".wumode/worktrees").join(name);
                        if current.exists() {
                            current
                        } else {
                            repo.join(".witchup/worktrees").join(name)
                        }
                    },
                    format!("refs/heads/codex/{name}"),
                    name,
                )
            }
        };
        let git = repo.join(".git");
        let admin = git.join("worktrees").join(name);
        let path = root.join(FILE);
        let mut pins = Pins::default();
        for dir in [
            &root,
            &admin,
            git.join("refs/heads/codex").as_path(),
            path.parent().ok_or("source")?,
        ] {
            pins.dir(dir)?;
        }
        let mut refs = Vec::new();
        let normal = |p: &Path| p.to_string_lossy().replace('\\', "/");
        for (file, value) in [
            (root.join(".git"), format!("gitdir: {}", normal(&admin))),
            (admin.join("gitdir"), normal(&root.join(".git"))),
            (admin.join("commondir"), "../..".into()),
            (admin.join("HEAD"), format!("ref: {reference}")),
            (git.join(&reference), base.to_owned()),
        ] {
            let f = open(&file, false)?;
            if links(&f)? != 1 || read(&f)?.trim_ascii_end() != value.as_bytes() {
                return Err("wrong branch or baseline".into());
            }
            refs.push(f);
        }
        refs.push(open(&git.join("config"), false)?);
        // Query only the origin URL. No helper, hook or remote connection.
        let remote = Command::new(r"C:\Program Files\Git\cmd\git.exe")
            .current_dir(repo)
            .env_clear()
            .env("SYSTEMROOT", std::env::var("SYSTEMROOT")?)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .args([
                "config",
                "--no-includes",
                "--file",
                ".git/config",
                "--get-all",
                "remote.origin.url",
            ])
            .output()?;
        let origin = remote.stdout.trim_ascii_end();
        if !remote.status.success()
            || !remote.stderr.is_empty()
            || (origin != REMOTE.as_bytes() && origin != LEGACY_REMOTE.as_bytes())
        {
            return Err("wrong remote".into());
        }
        let source = File::options()
            .read(true)
            .write(write)
            .share_mode(if write { 0 } else { FILE_SHARE_READ })
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        if source.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || links(&source)? != 1
        {
            return Err("redirected or shared source".into());
        }
        let data = read(&source)?;
        if expected != Some(format!("{:x}", sha2::Sha256::digest(&data)).as_str()) {
            return Err("unreviewed preimage".into());
        }
        let change = replacement(&data)?;
        let dir = identity(&open(&root, true)?)?;
        let baseline = Baseline {
            workspace: dir,
            branch: hash(&reference),
            remote: hash(REMOTE),
            head: hash(base),
            file: hash([dir, identity(&source)?].concat()),
            contents: hash(&data),
        };
        Ok(Self {
            checkout: root,
            main: repo.to_owned(),
            _pins: pins,
            _refs: refs,
            source,
            baseline,
            change,
        })
    }
    pub fn bound(&self, workspace: [u8; 32]) -> Baseline {
        Baseline {
            workspace,
            ..self.baseline
        }
    }
    fn verify_written(&self) -> Result<[u8; 32]> {
        // The same exclusive handle and pinned parent survive until the ledger
        // records the verified change. Also recheck the link count on exit.
        if links(&self.source)? != 1
            || read(&self.source)? != self.change
            || hash([self.baseline.workspace, identity(&self.source)?].concat())
                != self.baseline.file
        {
            return Err("write not confirmed".into());
        }
        Ok(hash(&self.change))
    }
    pub fn write(&mut self, live: impl Fn() -> bool) -> Result<[u8; 32]> {
        self.source.rewind()?;
        if !live()
            || links(&self.source)? != 1
            || hash(read(&self.source)?) != self.baseline.contents
        {
            return Err("write revoked".into());
        }
        self.source.rewind()?;
        if !live() {
            return Err("authorization expired".into());
        }
        self.source.write_all(&self.change)?;
        self.source.set_len(self.change.len() as u64)?;
        self.source.sync_all()?;
        self.verify_written()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_checkout_drift_stop_and_apply() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = temp.path();
        let git = |args: &[&str]| -> Result<String> {
            let out = Command::new(r"C:\Program Files\Git\cmd\git.exe")
                .current_dir(repo)
                .env_clear()
                .env("SYSTEMROOT", std::env::var("SYSTEMROOT")?)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "NUL")
                .args([
                    "-c",
                    "user.name=fixture",
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "core.autocrlf=false",
                ])
                .args(args)
                .output()?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
            }
            Ok(String::from_utf8(out.stdout)?.trim().to_owned())
        };
        let source = repo.join(FILE);
        std::fs::create_dir_all(source.parent().unwrap())?;
        std::fs::write(&source, OLD)?;
        git(&["init", "-b", "main"])?;
        git(&["add", FILE])?;
        git(&["commit", "-m", "fixture"])?;
        let base = git(&["rev-parse", "HEAD"])?;
        git(&["remote", "add", "origin", REMOTE])?;
        git(&[
            "worktree",
            "add",
            "-b",
            REF.strip_prefix("refs/heads/").unwrap(),
            TREE,
            &base,
        ])?;
        let checkout = repo.join(TREE).join(FILE);
        let digest = format!("{:x}", sha2::Sha256::digest(OLD));
        let canonical =
            std::path::PathBuf::from(git(&["rev-parse", "--show-toplevel"])?.replace('/', "\\"));
        let state = tempfile::tempdir()?;
        let path = crate::edits::task::TaskTree::prepare_delegated(
            state.path(),
            &canonical,
            |_| true,
            || true,
        )?;
        let name = path.file_name().unwrap().to_str().unwrap();
        let scoped = Tree::inspect_task(&canonical, &base, Some(&digest), false, Some(name))?;
        assert_eq!(scoped.checkout, path);
        drop(scoped);
        assert!(
            Tree::inspect_task(&canonical, &base, Some(&digest), false, Some("../other")).is_err()
        );
        let check = || Tree::inspect_task(&canonical, &base, Some(&digest), true, None);
        let reviewed = check()?.baseline;
        let parked = repo.join("parked");
        std::fs::rename(&checkout, &parked)?;
        std::fs::write(&checkout, OLD)?;
        let replaced = check()?.baseline;
        assert_eq!(reviewed.contents, replaced.contents);
        assert_ne!(reviewed.fingerprint(), replaced.fingerprint());
        std::fs::remove_file(&checkout)?;
        std::fs::rename(parked, &checkout)?;
        assert_eq!(reviewed.fingerprint(), check()?.baseline.fingerprint());
        git(&[
            "remote",
            "set-url",
            "origin",
            "https://example.invalid/other.git",
        ])?;
        assert!(matches!(check(),Err(e) if e.to_string()=="wrong remote"));
        git(&["remote", "set-url", "origin", REMOTE])?;
        git(&["-C", TREE, "commit", "--allow-empty", "-m", "drift"])?;
        assert!(matches!(check(),Err(e) if e.to_string()=="wrong branch or baseline"));
        git(&["update-ref", REF, &base])?;
        std::fs::write(&checkout, "other")?;
        assert!(matches!(check(),Err(e) if e.to_string()=="unreviewed preimage"));
        std::fs::write(&checkout, OLD)?;
        {
            let mut selected = check()?;
            let calls = std::cell::Cell::new(0);
            assert!(
                selected
                    .write(|| {
                        calls.set(calls.get() + 1);
                        calls.get() == 1
                    })
                    .is_err()
            );
            assert_eq!(calls.get(), 2);
            assert_eq!(read(&selected.source)?, OLD.as_bytes());
            assert!(selected.verify_written().is_err());
            assert_eq!(selected.write(|| true)?, hash(&selected.change));
            assert!(selected.write(|| true).is_err());
            selected.source.rewind()?;
            selected.source.write_all(b"x")?;
            assert!(selected.verify_written().is_err());
            selected.source.rewind()?;
            selected.source.write_all(&selected.change)?;
            selected.source.sync_all()?;
            selected.verify_written()?;
        }
        assert_eq!(std::fs::read(checkout)?, replacement(OLD.as_bytes())?);
        assert!(check().is_err());
        assert_eq!(std::fs::read_to_string(source)?, OLD);
        assert_eq!(git(&["rev-parse", "HEAD"])?, base);
        assert!(git(&["status", "--porcelain", "--untracked-files=no"])?.is_empty());
        Ok(())
    }
    #[test]
    fn one_exact_hunk_and_preserve_line_endings() {
        for newline in ["\r\n", "\n"] {
            let old = OLD.replace('\n', newline);
            assert!(replacement(old.repeat(2).as_bytes()).is_err());
            let new = String::from_utf8(replacement(old.as_bytes()).unwrap()).unwrap();
            assert!(new.contains(PREDICATE) && new.contains(newline));
            assert!(replacement(new.as_bytes()).is_err());
        }
    }
}
