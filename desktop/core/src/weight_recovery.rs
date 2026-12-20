//! Restoration is an explicit, one-shot operation. No automatic replay.
use super::*;
use std::io::{Seek, Write};
#[derive(PartialEq)]
struct Proof {
    name: String,
    digest: [u8; 32],
    bytes: u64,
    source: String,
}
fn binding(c: &Connection, id: i64) -> Result<[u8; 32]> {
    let data:String=c.query_row("SELECT json_array(id,hex(scope),relative,hex(stamp),hex(digest),bytes,token) FROM local_holds WHERE id=?",[id],|r|r.get(0))?;
    Ok(Sha256::new()
        .chain_update(b"weight-recovery-v1")
        .chain_update(data)
        .finalize()
        .into())
}
pub(super) fn record(c: &Connection, id: i64, source: &str) -> Result<()> {
    let sealed = crate::coordinator::local_data(binding(c, id)?, source.as_bytes(), true)?;
    c.execute(
        "INSERT INTO weight_receipts VALUES(?,?)",
        params![id, sealed],
    )?;
    Ok(())
}
fn proof(c: &Connection, g: &Grant, id: i64, phase: &str) -> Result<Proof> {
    let (name,digest,bytes,sealed):(String,[u8;32],u64,Vec<u8>)=c.query_row("SELECT h.relative,h.digest,h.bytes,r.sealed FROM local_holds h JOIN weight_receipts r ON r.hold=h.id WHERE h.id=? AND h.scope=? AND h.phase=?",params![id,g.scope()?,phase],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    let source = String::from_utf8(crate::coordinator::local_data(
        binding(c, id)?,
        &sealed,
        false,
    )?)?;
    if !source_ok(&source) || !supported(&name) || name.contains('\\') || bytes == 0 {
        return Err("invalid registration".into());
    }
    Ok(Proof {
        name,
        digest,
        bytes,
        source,
    })
}
fn clear(c: &Connection, g: &Grant, name: &str) -> Result<PathBuf> {
    let path = relative_path(g, name)?;
    standalone(&path)?;
    let folded = PathBuf::from(path.to_str().ok_or("invalid path")?.to_lowercase());
    if rules(c)?
        .iter()
        .any(|r| r.kind != "allow" && folded.starts_with(&r.path))
        || !matches!(fs::symlink_metadata(&path),Err(e) if e.kind()==io::ErrorKind::NotFound)
    {
        return Err("protected or occupied".into());
    }
    Ok(path)
}
pub(in crate::scan::cleanup) fn disposable(c: &Connection, g: &Grant, id: i64) -> Result<()> {
    let item = proof(c, g, id, "held")?;
    clear(c, g, &item.name)?;
    Ok(())
}
#[derive(Serialize)]
pub struct Available {
    pub id: i64,
    pub relative: String,
    pub bytes: u64,
}
pub(in crate::scan::cleanup) fn available(c: &Connection) -> Result<Vec<Available>> {
    Ok(c.prepare("SELECT h.id,h.relative,h.bytes FROM local_holds h JOIN weight_receipts r ON r.hold=h.id WHERE h.phase='purged' ORDER BY h.id DESC")?.query_map([],|r|Ok(Available{id:r.get(0)?,relative:r.get(1)?,bytes:r.get(2)?}))?.collect::<rusqlite::Result<_>>()?)
}
struct Partial {
    file: File,
    published: bool,
}
impl Drop for Partial {
    fn drop(&mut self) {
        if !self.published {
            let info = FILE_DISPOSITION_INFO { DeleteFile: true };
            unsafe {
                SetFileInformationByHandle(
                    self.file.as_raw_handle(),
                    FileDispositionInfo,
                    std::ptr::from_ref(&info).cast(),
                    std::mem::size_of_val(&info) as u32,
                );
            }
        }
    }
}
type Sink<'a> = dyn FnMut(&[u8]) -> Result<()> + 'a;
pub fn recover(
    dir: &Path,
    root: &Path,
    id: i64,
    image: &Image,
    confirm: impl FnOnce(&str) -> bool,
    live: &dyn Fn() -> bool,
) -> Result<bool> {
    restore_from(dir, root, id, image, confirm, live, |url, sink| {
        crate::models::https::fetch(url, sink, live)
    })
}
pub(super) fn restore_from(
    dir: &Path,
    root: &Path,
    id: i64,
    image: &Image,
    confirm: impl FnOnce(&str) -> bool,
    live: &dyn Fn() -> bool,
    fetch: impl FnOnce(&str, &mut Sink) -> Result<()>,
) -> Result<bool> {
    let grant = Grant::local(root, &[dir.to_owned()], true)?;
    let mut c = database(dir)?;
    let item = proof(&c, &grant, id, "purged")?;
    let dest = clear(&c, &grant, &item.name)?;
    let object = format!("#{id}");
    if !live()
        || !confirm(&format!(
            "仅从已登记的公开来源重新下载并核对完整摘要？将向 Hugging Face 及其官方分发域名请求此链接。不使用登录、代理或个人密钥。\n{}\n{} 字节\n目标 {}",
            item.source,
            item.bytes,
            dest.display()
        ))
        || !live()
    {
        cancelled(dir, object, "weight_recover")?;
        return Ok(false);
    }
    audited(dir, object, "weight_recover", || {
        let pins = local_directory(&grant.root)?;
        crate::coordinator::Ledger::require_idle(dir, &pins)?;
        if grant.capacity()?.2.saturating_sub(128 * 1024 * 1024) < item.bytes {
            return Err("insufficient space".into());
        }
        let nonce: String = c.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let tmp = grant.root.join(format!(".witchup-{nonce}.part"));
        let file = File::options()
            .write(true)
            .create_new(true)
            .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&tmp)?;
        let mut partial = Partial {
            file,
            published: false,
        };
        let mut size = 0u64;
        fetch(&item.source, &mut |chunk| {
            size = size.checked_add(chunk.len() as u64).ok_or("overflow")?;
            if !live() || size > item.bytes {
                return Err("interrupted or oversized".into());
            }
            partial.file.write_all(chunk)?;
            Ok(())
        })?;
        if !live() || size != item.bytes {
            return Err("incomplete".into());
        }
        partial.file.sync_all()?;
        partial.file.rewind()?;
        let mut worker = Worker::spawn(&image.path, image.digest, |_| Ok(()))?;
        let result = worker.inspect(
            Request {
                job: 1,
                sequence: 1,
                hash: true,
            },
            &partial.file,
            live,
        )?;
        if result.digest != Some(item.digest)
            || result.logical != item.bytes
            || links(&partial.file)? != 1
        {
            return Err("unverified".into());
        }
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        grant.check_root()?;
        crate::coordinator::Ledger::require_idle(dir, &pins)?;
        if proof(&tx, &grant, id, "purged")? != item
            || clear(&tx, &grant, &item.name)? != dest
            || !live()
        {
            return Err("changed".into());
        }
        rename(&partial.file, &dest)?;
        partial.published = true;
        tx.execute("UPDATE local_holds SET phase='downloaded' WHERE id=?", [id])?;
        tx.commit()?;
        Ok(true)
    })
}
