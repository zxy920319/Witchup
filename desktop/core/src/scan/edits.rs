//! Local, native-picker-only text batches. No path, token or text is exposed to Hub or a harness.
use super::*;
pub mod task;
use crate::{
    coordinator::{Ledger, local_data},
    review::checkout_identity,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, Write};
type Key = [u8; 16];
#[derive(Serialize, Deserialize)]
struct Entry {
    name: String,
    identity: [u8; 32],
    old: String,
    new: String,
}
#[derive(Serialize, Deserialize)]
struct Batch {
    key: Key,
    root: PathBuf,
    scope: Vec<u8>,
    stage: String,
    items: Vec<Entry>,
}
#[derive(Serialize)]
pub struct Note {
    pub key: Key,
    pub stage: String,
    pub items: Vec<Proof>,
}
#[derive(Serialize)]
pub struct Proof {
    pub name: String,
    pub before: String,
    pub after: String,
}
#[derive(Serialize)]
pub struct Draft {
    pub key: Key,
    pub items: Vec<(String, String)>,
}
fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}
fn db(dir: &Path) -> Result<Connection> {
    let c = control(dir)?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS edit_book(id BLOB PRIMARY KEY,sealed BLOB NOT NULL CHECK(length(sealed)<=131072),created INTEGER DEFAULT(unixepoch()));")?;
    Ok(c)
}
fn entropy(key: Key) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"local-text-v1")
        .chain_update(key)
        .finalize()
        .into()
}
fn decode(key: Key, data: Vec<u8>) -> Result<Batch> {
    let b: Batch = serde_json::from_slice(&local_data(entropy(key), &data, false)?)?;
    if b.key != key || b.items.is_empty() || b.items.len() > 12 {
        return Err("invalid journal".into());
    }
    Ok(b)
}
impl Batch {
    fn note(&self) -> Note {
        Note {
            key: self.key,
            stage: self.stage.clone(),
            items: self
                .items
                .iter()
                .map(|r| Proof {
                    name: r.name.clone(),
                    before: digest(&r.old),
                    after: digest(&r.new),
                })
                .collect(),
        }
    }
    fn save(&mut self, c: &Connection, stage: &str) -> Result<()> {
        self.stage = stage.to_owned();
        let payload = serde_json::to_vec(self)?;
        if payload.len() > 128000 {
            return Err("batch too large".into());
        }
        let sealed = local_data(entropy(self.key), &payload, true)?;
        c.execute("INSERT INTO edit_book(id,sealed) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET sealed=excluded.sealed",params![self.key,sealed])?;
        Ok(())
    }
}
pub fn list(dir: &Path) -> Result<Vec<Note>> {
    let c = db(dir)?;
    let mut q = c.prepare("SELECT id,sealed FROM edit_book ORDER BY rowid DESC LIMIT 100")?;
    let mut rows = q.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(decode(r.get(0)?, r.get(1)?)?.note())
    }
    Ok(out)
}
fn validate(value: &str) -> Result<()> {
    if value.len()>65536||value.contains('\0')||regex::Regex::new(r#"(?i)-----BEGIN [^-]*PRIVATE KEY|(?:password|passwd|token|api[_-]?key|secret)["']?\s*[:=]\s*\S|\b(?:ghp_|github_pat_|sk-|wu2_)[\w-]{12,}"#)?.is_match(value){return Err("unsupported content".into())}
    Ok(())
}
fn target(root: &Path, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.is_empty()||name.starts_with('.')||name.ends_with([' ','.'])||name.contains(['\\','/',':','~'])||
 name.chars().any(|v|v.is_control()||matches!(v,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))||
 !matches!(ext.as_str(),"md"|"txt"|"py"|"js"|"ts"|"tsx"|"jsx"|"go"|"rs"|"css"|"html"|"csv"|"json"|"yaml"|"yml"|"toml")||
 cleanup::blocked(&path)||path.components().filter_map(|p|if let std::path::Component::Normal(n)=p{Some(n.to_string_lossy())}else{None}).any(|p|p.starts_with('.')||p.contains('~')||["credential","password","secret","token","keychain","private"].iter().any(|w|p.to_ascii_lowercase().contains(w)))||
 regex::Regex::new("(?i)credential|password|passwd|secret|token|keychain|private|id_rsa|id_ed25519|^(env|config|auth|cookies?)\\.")?.is_match(name){
 return Err("unsupported name".into())
 }
    Ok(path)
}
fn pinned(path: &Path, write: bool) -> Result<File> {
    let prior = fs::symlink_metadata(path)?;
    if prior.file_attributes()
        & (BLOCK | FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)
        != 0
        || !prior.is_file()
    {
        return Err("unsafe file".into());
    }
    let f = File::options()
        .read(true)
        .write(write)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.len() > 65536
        || m.file_attributes()
            & (BLOCK | FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)
            != 0
        || links(&f)? != 1
    {
        return Err("unsafe file".into());
    }
    crate::file_checks::single_stream(path)?;
    Ok(f)
}
fn read(f: &mut File) -> Result<String> {
    f.rewind()?;
    let mut text = String::new();
    f.take(65537).read_to_string(&mut text)?;
    validate(&text)?;
    Ok(text)
}
fn allowed(dir: &Path, grant: &Grant, path: &Path) -> Result<()> {
    grant.check_root()?;
    Ledger::require_idle(dir, &grant.pins)?;
    let p = path.to_string_lossy().to_lowercase();
    if cleanup::exclusions(dir)?
        .iter()
        .any(|x| Path::new(&p).starts_with(x))
    {
        return Err("protected".into());
    }
    Ok(())
}
pub struct Session {
    batch: Batch,
    opened: std::time::Instant,
    reviewed: bool,
}
impl Session {
    pub fn inspect(
        dir: &Path,
        paths: &[PathBuf],
        consent: impl FnOnce(&str) -> bool,
    ) -> Result<(Self, Draft)> {
        if paths.is_empty() || paths.len() > 12 {
            return Err("batch".into());
        }
        let parent = paths[0].parent().ok_or("parent")?;
        let grant = Grant::local(parent, &[dir.to_owned()], false)?;
        if parent.parent().is_none() {
            return Err("drive root".into());
        }
        let mut names = Vec::new();
        for p in paths {
            let n = p.file_name().and_then(|x| x.to_str()).ok_or("name")?;
            if p.parent() != Some(parent) || p != &parent.join(n) {
                return Err("different parent".into());
            }
            let path = target(&grant.root, n)?;
            allowed(dir, &grant, &path)?;
            names.push(n.to_owned())
        }
        if !consent(&format!("{}\n{}", grant.root.display(), names.join("\n"))) {
            return Err("cancelled".into());
        }
        let key = db(dir)?.query_row("SELECT randomblob(16)", [], |r| r.get(0))?;
        let mut items: Vec<Entry> = Vec::new();
        for name in names {
            let path = target(&grant.root, &name)?;
            let mut file = pinned(&path, false)?;
            let identity = checkout_identity(&file)?;
            if items.iter().any(|v| v.identity == identity) {
                return Err("duplicate".into());
            }
            items.push(Entry {
                name,
                identity,
                old: read(&mut file)?,
                new: String::new(),
            });
        }
        let batch = Batch {
            key,
            scope: grant.scope()?,
            root: grant.root.clone(),
            items,
            stage: String::new(),
        };
        if serde_json::to_vec(&batch)?.len() > 120000 {
            return Err("large".into());
        }
        let draft = Draft {
            key,
            items: batch
                .items
                .iter()
                .map(|v| (v.name.clone(), v.old.clone()))
                .collect(),
        };
        Ok((
            Self {
                batch,
                opened: std::time::Instant::now(),
                reviewed: false,
            },
            draft,
        ))
    }
    pub fn preview(&mut self, dir: &Path, key: Key, changes: Vec<String>) -> Result<Note> {
        self.reviewed = false;
        if self.batch.key != key
            || self.opened.elapsed().as_secs() >= 900
            || changes.len() != self.batch.items.len()
        {
            return Err("stale".into());
        }
        for (r, new) in self.batch.items.iter_mut().zip(changes) {
            validate(&new)?;
            if r.old == new {
                return Err("unchanged".into());
            }
            r.new = new;
        }
        if serde_json::to_vec(&self.batch)?.len() > 128000 {
            return Err("large".into());
        }
        locks(dir, &self.batch, false, false)?;
        self.reviewed = true;
        self.batch.stage = "preview".into();
        Ok(self.batch.note())
    }
    pub fn apply(
        mut self,
        dir: &Path,
        key: Key,
        after: &[String],
        confirm: impl FnOnce(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<Note> {
        if self.batch.key != key
            || !self.reviewed
            || self.opened.elapsed().as_secs() >= 900
            || !self
                .batch
                .items
                .iter()
                .map(|r| digest(&r.new))
                .eq(after.iter().cloned())
        {
            return Err("stale".into());
        }
        execute(
            dir,
            &mut self.batch,
            false,
            |s| confirm(s) && self.opened.elapsed().as_secs() < 900,
            live,
        )
    }
}

fn locks(dir: &Path, b: &Batch, write: bool, undo: bool) -> Result<(Grant, Vec<File>)> {
    let g = Grant::local(&b.root, &[dir.to_owned()], false)?;
    if g.scope()? != b.scope {
        return Err("replaced directory".into());
    }
    let mut files = Vec::new();
    for r in &b.items {
        let path = target(&g.root, &r.name)?;
        allowed(dir, &g, &path)?;
        let mut f = pinned(&path, write)?;
        if checkout_identity(&f)? != r.identity {
            return Err("replaced file".into());
        }
        let value = read(&mut f)?;
        if value != r.old && (!undo || value != r.new) {
            return Err("concurrent change".into());
        }
        files.push(f);
    }
    Ok((g, files))
}
fn execute(
    dir: &Path,
    b: &mut Batch,
    undo: bool,
    confirm: impl FnOnce(&str) -> bool,
    live: impl Fn() -> bool,
) -> Result<Note> {
    let names = b
        .items
        .iter()
        .map(|r| {
            format!(
                "{} · {} → {}",
                r.name,
                &digest(if undo { &r.new } else { &r.old })[..12],
                &digest(if undo { &r.old } else { &r.new })[..12]
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    if !confirm(&format!("{}\n{names}", b.root.display())) || !live() {
        return Err("declined".into());
    }
    let (g, mut files) = locks(dir, b, true, undo)?;
    let c = db(dir)?;
    b.save(&c, if undo { "restoring" } else { "applying" })?;
    for (r, file) in b.items.iter().zip(&mut files) {
        allowed(dir, &g, &target(&g.root, &r.name)?)?;
        let current = read(file)?;
        if undo && current == r.old {
            continue;
        }
        let (expected, wanted) = if undo {
            (&r.new, &r.old)
        } else {
            (&r.old, &r.new)
        };
        if current != *expected || links(file)? != 1 || !live() {
            return Err("changed".into());
        }
        file.rewind()?;
        #[cfg(test)]
        if crate::names::env_var("WUMODE_EDIT_FIXTURE", "WITCHUP_EDIT_FIXTURE").as_deref() == Ok("torn") {
            file.write_all(&wanted.as_bytes()[..2])?;
            file.sync_all()?;
            std::process::exit(59);
        }
        file.write_all(wanted.as_bytes())?;
        file.set_len(wanted.len() as u64)?;
        file.sync_all()?;
        if read(file)? != *wanted {
            return Err("unconfirmed".into());
        }
    }
    b.save(&c, if undo { "restored" } else { "applied" })?;
    Ok(b.note())
}
/// A torn write cannot reliably be distinguished from a later user edit.
/// Offer the original separately without overwriting either version.
pub fn original(
    dir: &Path,
    key: Key,
    index: usize,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<(String, String)> {
    let c = db(dir)?;
    let b = decode(
        key,
        c.query_row("SELECT sealed FROM edit_book WHERE id=?", [key], |r| {
            r.get(0)
        })?,
    )?;
    if !matches!(b.stage.as_str(), "applying" | "restoring" | "applied") {
        return Err("not recoverable".into());
    }
    let item = b.items.get(index).ok_or("unknown file")?;
    let g = Grant::local(&b.root, &[dir.to_owned()], false)?;
    let path = target(&g.root, &item.name)?;
    if g.scope()? != b.scope {
        return Err("replaced directory".into());
    }
    allowed(dir, &g, &path)?;
    if !confirm(&format!(
        "{}\nSHA-256 {}",
        path.display(),
        digest(&item.old)
    )) {
        return Err("declined".into());
    }
    allowed(dir, &g, &path)?;
    if checkout_identity(&pinned(&path, false)?)? != item.identity {
        return Err("replaced file".into());
    }
    Ok((item.name.clone(), item.old.clone()))
}
pub fn rollback(
    dir: &Path,
    key: Key,
    confirm: impl FnOnce(&str) -> bool,
    live: impl Fn() -> bool,
) -> Result<Note> {
    let c = db(dir)?;
    let mut b = decode(
        key,
        c.query_row("SELECT sealed FROM edit_book WHERE id=?", [key], |r| {
            r.get(0)
        })?,
    )?;
    if !matches!(b.stage.as_str(), "applying" | "applied" | "restoring") {
        return Err("not recoverable".into());
    }
    execute(dir, &mut b, true, confirm, live)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn after(n: Note) -> Vec<String> {
        n.items.into_iter().map(|p| p.after).collect()
    }
    #[test]
    #[ignore = "only launched by edit_host_loss"]
    fn sacrificial_editor() -> Result<()> {
        if !matches!(
            crate::names::env_var("WUMODE_EDIT_FIXTURE", "WITCHUP_EDIT_FIXTURE").as_deref(),
            Ok("temporary" | "torn")
        ) {
            return Err("no fixture".into());
        }
        let root = std::env::current_dir()?;
        let dir = root.join("state");
        fs::create_dir(&dir)?;
        let paths = [root.join("first.md"), root.join("second.txt")];
        for p in &paths {
            File::create_new(p)?.write_all(b"old")?;
        }
        let (mut session, draft) = Session::inspect(&dir, &paths, |_| true)?;
        let proofs =
            after(session.preview(&dir, draft.key, vec!["new-a".into(), "new-b".into()])?);
        let calls = std::cell::Cell::new(0);
        session.apply(
            &dir,
            draft.key,
            &proofs,
            |_| true,
            || {
                calls.set(calls.get() + 1);
                if calls.get() == 3 {
                    std::process::exit(58)
                }
                true
            },
        )?;
        Err("fault missed".into())
    }
    #[test]
    fn edit_host_loss() -> Result<()> {
        let root = tempfile::Builder::new().prefix("edit-sample-").tempdir()?;
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "scan::edits::tests::sacrificial_editor",
            ])
            .current_dir(root.path())
            .env_remove("DEEPSEEK_API_KEY")
            .env("WUMODE_EDIT_FIXTURE", "temporary")
            .status()?;
        assert_eq!(status.code(), Some(58));
        let dir = root.path().join("state");
        crate::recover(&dir)?;
        let log = list(&dir)?;
        assert_eq!(log[0].stage, "applying");
        assert_eq!(fs::read(root.path().join("first.md"))?, b"new-a");
        assert_eq!(fs::read(root.path().join("second.txt"))?, b"old");
        rollback(&dir, log[0].key, |_| true, || true)?;
        assert_eq!(fs::read(root.path().join("first.md"))?, b"old");
        Ok(())
    }
    #[test]
    fn torn_write_preserves_both_versions() -> Result<()> {
        let root = tempfile::Builder::new().prefix("edit-sample-").tempdir()?;
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "scan::edits::tests::sacrificial_editor",
            ])
            .current_dir(root.path())
            .env_remove("DEEPSEEK_API_KEY")
            .env("WUMODE_EDIT_FIXTURE", "torn")
            .status()?;
        assert_eq!(status.code(), Some(59));
        let dir = root.path().join("state");
        crate::recover(&dir)?;
        let key = list(&dir)?[0].key;
        let path = root.path().join("first.md");
        assert_eq!(fs::read(&path)?, b"ned");
        assert!(rollback(&dir, key, |_| true, || true).is_err());
        assert!(original(&dir, key, 0, |_| false).is_err());
        assert!(original(&dir, key, 2, |_| panic!()).is_err());
        assert_eq!(
            original(&dir, key, 0, |_| true)?,
            ("first.md".into(), "old".into())
        );
        assert_eq!(fs::read(&path)?, b"ned");
        fs::write(&path, b"user revision")?;
        assert!(rollback(&dir, key, |_| true, || true).is_err());
        assert_eq!(fs::read(&path)?, b"user revision");
        fs::rename(&path, root.path().join("saved.md"))?;
        fs::write(&path, b"other")?;
        assert!(original(&dir, key, 0, |_| true).is_err());
        Ok(())
    }
    #[test]
    fn protected_and_cancelled() -> Result<()> {
        let state = tempfile::tempdir()?;
        let root = tempfile::Builder::new().prefix("edit-sample-").tempdir()?;
        let d = state.path();
        for n in [
            "token.txt",
            ".hidden.md",
            "file.exe",
            "config.toml",
            "..\\escape.md",
            "auth.json",
            "x:stream.md",
        ] {
            assert!(target(root.path(), n).is_err())
        }
        for ext in [
            "md", "txt", "py", "js", "ts", "tsx", "jsx", "go", "rs", "css", "html", "csv", "json",
            "yaml", "yml", "toml",
        ] {
            let item = root.path().join(format!("file.{ext}"));
            fs::write(&item, b"example")?;
            let (_, draft) = Session::inspect(d, &[item], |_| true)?;
            assert_eq!(draft.items[0].1, "example");
        }
        let p = root.path().join("a.md");
        let q = root.path().join("b.txt");
        fs::write(&p, "token = marker")?;
        assert!(Session::inspect(d, std::slice::from_ref(&p), |_| true).is_err());
        fs::write(&p, "sample")?;
        fs::hard_link(&p, &q)?;
        assert!(Session::inspect(d, std::slice::from_ref(&p), |_| true).is_err());
        fs::remove_file(&q)?;
        let (mut session, draft) = Session::inspect(d, std::slice::from_ref(&p), |_| true)?;
        let proofs = after(session.preview(d, draft.key, vec!["next".into()])?);
        assert!(
            session
                .apply(d, draft.key, &proofs, |_| false, || true)
                .is_err()
        );
        assert_eq!(fs::read_to_string(p)?, "sample");
        assert!(list(d)?.is_empty());
        Ok(())
    }
    #[test]
    fn batch_conflict_interruption_and_recovery() -> Result<()> {
        let state = tempfile::tempdir()?;
        let root = tempfile::Builder::new().prefix("edit-sample-").tempdir()?;
        let d = state.path();
        let paths = [root.path().join("a.txt"), root.path().join("b.md")];
        let original = "private-test-marker-123";
        fs::write(&paths[0], original)?;
        for step in 0..3 {
            fs::write(&paths[1], "old")?;
            let (mut session, draft) = Session::inspect(d, &paths, |_| true)?;
            let key = draft.key;
            let preview = session.preview(d, key, vec!["new-a".into(), "new-b".into()])?;
            assert_eq!(preview.items[0].before, digest(original));
            assert_eq!(preview.items[1].before, digest("old"));
            let hashes = after(preview);
            assert_eq!(hashes, [digest("new-a"), digest("new-b")]);
            assert_eq!(fs::read_to_string(&paths[1])?, "old");
            assert_eq!(fs::read_to_string(&paths[0])?, original);
            if step == 0 {
                fs::write(&paths[1], "external")?;
            }
            let calls = std::cell::Cell::new(0);
            let result = session.apply(
                d,
                key,
                &hashes,
                |_| true,
                || {
                    calls.set(calls.get() + 1);
                    step != 1 || calls.get() < 3
                },
            );
            if step == 0 {
                assert!(result.is_err());
                assert!(list(d)?.is_empty());
                assert_eq!(fs::read_to_string(&paths[0])?, original);
                continue;
            }
            assert_eq!(result.is_ok(), step == 2);
            crate::recover(d)?;
            assert_eq!(
                list(d)?[0].stage,
                if step == 1 { "applying" } else { "applied" }
            );
            assert_eq!(fs::read_to_string(&paths[0])?, "new-a");
            if step == 2 {
                fs::write(&paths[1], "user")?;
                assert!(rollback(d, key, |_| true, || true).is_err());
                assert_eq!(fs::read_to_string(&paths[1])?, "user");
                fs::write(&paths[1], "new-b")?;
            }
            assert_eq!(rollback(d, key, |_| true, || true)?.stage, "restored");
            assert_eq!(fs::read_to_string(&paths[0])?, original);
            assert_eq!(fs::read_to_string(&paths[1])?, "old");
            assert!(rollback(d, key, |_| panic!(), || true).is_err());
            let blob: Vec<u8> =
                db(d)?.query_row("SELECT sealed FROM edit_book WHERE id=?", [key], |r| {
                    r.get(0)
                })?;
            assert!(
                !blob
                    .windows(original.len())
                    .any(|x| x == original.as_bytes())
            );
            assert!(decode([0; 16], blob).is_err());
        }
        Ok(())
    }
}
