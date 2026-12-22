//! Optional single-file NTFS compression of an intact staged copy only.
use super::*;
use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_COMPRESSION};

#[derive(serde::Serialize)]
pub struct SpaceChange {
    pub before: u64,
    pub after: u64,
}
fn allocation(file: &File) -> Result<u64> {
    let mut info = FILE_STANDARD_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStandardInfo,
            std::ptr::from_mut(&mut info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(info.AllocationSize.try_into()?)
}
impl DependencyPlan<'_> {
    pub fn compression_candidate(&self, compress: bool) -> Option<(&Path, u64)> {
        if !self.restore {
            return None;
        }
        self.before
            .standalone
            .iter()
            .filter(|(_, (_, compressed))| *compressed != compress)
            .max_by_key(|(_, (bytes, _))| *bytes)
            .map(|(key, (bytes, _))| (key.as_path(), *bytes))
    }
    pub fn change_compression(
        mut self,
        compress: bool,
        live: &dyn Fn() -> bool,
    ) -> Result<SpaceChange> {
        let key = self
            .compression_candidate(compress)
            .ok_or("no eligible file")?
            .0
            .to_owned();
        cleanup::audited(
            self.dir,
            self.name.into(),
            if compress { "compress" } else { "expand" },
            || {
                self.verify_record()?;
                let mut c = self.db()?;
                let rules = cleanup::rules(&c)?;
                let mut fence = crate::refresh::Refresh::new();
                if self.snapshot(true, live, Some(&mut fence))? != self.before {
                    return Err("changed".into());
                }
                let path = self.path(true).join(key.strip_prefix(self.name)?);
                let _pins = local_directory(path.parent().ok_or("invalid path")?)?;
                let mut worker = Worker::spawn(&self.image.path, self.image.digest, |_| Ok(()))?;
                let file = File::options()
                    .read(true)
                    .write(true)
                    .share_mode(0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(&path)?;
                let meta = file.metadata()?;
                if !meta.is_file()
                    || meta.file_attributes() & (UNSAFE | FILE_ATTRIBUTE_SPARSE_FILE) != 0
                    || links(&file)? != 1
                {
                    return Err("unsafe file".into());
                }
                crate::file_checks::single_stream(&path)?;
                let mut h = Sha256::new();
                h.update(id(&file)?);
                h.update(meta.last_write_time().to_le_bytes());
                h.update(meta.len().to_le_bytes());
                let response = worker.inspect(
                    Request {
                        job: 1,
                        sequence: 1,
                        hash: true,
                    },
                    &file,
                    live,
                )?;
                h.update(response.digest.ok_or("digest")?);
                worker.finish()?;
                if self.before.files.get(&key) != Some(&h.finalize().into()) {
                    return Err("not held file".into());
                }
                let before = allocation(&file)?;
                let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                if cleanup::rules(&tx)? != rules || !live() || !fence.unchanged() {
                    return Err("changed".into());
                }
                let mode = if compress {
                    COMPRESSION_FORMAT_DEFAULT
                } else {
                    COMPRESSION_FORMAT_NONE
                };
                let mut returned = 0;
                if unsafe {
                    DeviceIoControl(
                        file.as_raw_handle(),
                        FSCTL_SET_COMPRESSION,
                        std::ptr::from_ref(&mode).cast(),
                        size_of_val(&mode) as u32,
                        std::ptr::null_mut(),
                        0,
                        &mut returned,
                        std::ptr::null_mut(),
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error().into());
                }
                file.sync_all()?;
                drop(file);
                tx.commit()?;
                let after = allocation(&exclusive(&path)?)?;
                self.before
                    .standalone
                    .get_mut(&key)
                    .ok_or("missing entry")?
                    .1 = compress;
                if self.snapshot(true, live, None)? != self.before {
                    return Err("recheck staged data".into());
                }
                Ok(SpaceChange { before, after })
            },
        )
    }
}
