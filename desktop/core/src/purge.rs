use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Held,
    Expired,
    LowRisk,
}
impl Mode {
    fn action(self) -> &'static str {
        match self {
            Self::Held => "purge",
            Self::Expired => "expire",
            Self::LowRisk => "low",
        }
    }
}

#[derive(PartialEq, Eq)]
struct Manifest {
    name: String,
    stamp: [u8; 32],
    digest: [u8; 32],
    token: String,
    bytes: u64,
    at: i64,
    rules: Vec<Rule>,
}

fn read(c: &Connection, g: &Grant, id: i64, mode: Mode) -> Result<Manifest> {
    let rs = rules(c)?;
    let m = c.query_row(
        "SELECT relative,stamp,digest,token,bytes,at FROM local_holds
         WHERE id=? AND scope=? AND phase='held' AND at>0 AND at<=unixepoch()-?",
        params![
            id,
            g.scope()?,
            if mode == Mode::Expired { 30 * 86400 } else { 0 }
        ],
        |r| {
            Ok(Manifest {
                name: r.get(0)?,
                stamp: r.get(1)?,
                digest: r.get(2)?,
                token: r.get(3)?,
                bytes: r.get(4)?,
                at: r.get(5)?,
                rules: rs,
            })
        },
    )?;
    if m.token.len() != 32 || !m.token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid locator".into());
    }
    Ok(m)
}

/// Own the grant and the exact database row shown in the native confirmation.
/// Never serialize a disposal capability into the WebView.
pub struct Disposal {
    dir: PathBuf,
    grant: Grant,
    id: i64,
    mode: Mode,
    manifest: Manifest,
}
impl Disposal {
    pub fn review(dir: &Path, root: &Path, id: i64, mode: Mode) -> Result<Self> {
        let grant = Grant::local(root, &[dir.to_owned()], true)?;
        let manifest = read(&database(dir)?, &grant, id, mode)?;
        leftovers::recovery_path(&grant, &manifest.name)?;
        Ok(Self {
            dir: dir.into(),
            grant,
            id,
            mode,
            manifest,
        })
    }
    pub fn name(&self) -> &str {
        &self.manifest.name
    }
    pub fn bytes(&self) -> u64 {
        self.manifest.bytes
    }
    pub fn cancel(self) -> Result<()> {
        cancelled(&self.dir, format!("#{}", self.id), self.mode.action())
    }
    pub fn confirmed(self, image: &Image, live: impl Fn() -> bool) -> Result<()> {
        audited(
            &self.dir,
            format!("#{}", self.id),
            self.mode.action(),
            || self.dispose(image, live),
        )
    }
    fn dispose(&self, image: &Image, live: impl Fn() -> bool) -> Result<()> {
        if !live() {
            return Err("cancelled".into());
        }
        self.grant.check_root()?;
        let m = &self.manifest;
        let original = leftovers::recovery_path(&self.grant, &m.name)?;
        let folder = original
            .parent()
            .ok_or("parent")?
            .join(".witchup-vault-hold");
        let _pins = local_directory(&folder)?;
        crate::coordinator::Ledger::require_idle(&self.dir, &_pins)?;
        let path = folder.join(format!("{}.hold", m.token));
        let f = verified(image, &path, &m.name, m.stamp, m.digest)?;
        crate::file_checks::single_stream(&path)?;
        let registered = self.mode == Mode::Held
            && weight::recovery::disposable(&database(&self.dir)?, &self.grant, self.id).is_ok();
        let output = self.mode == Mode::Held
            && leftovers::held_output(
                &database(&self.dir)?,
                self.id,
                &m.name,
                &original,
                &m.rules,
            )?;
        let kind = if output {
            "isolated output"
        } else if registered {
            "weight"
        } else {
            eligible(&self.dir, &original, &m.rules, &f).ok_or("protected")?
        };
        if (self.mode == Mode::LowRisk && kind != "low")
            || f.metadata()?.len() != m.bytes
            || original.try_exists()?
        {
            return Err("conflict".into());
        }
        let mut c = database(&self.dir)?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if registered {
            weight::recovery::disposable(&tx, &self.grant, self.id)?;
        }
        if read(&tx, &self.grant, self.id, self.mode)? != *m || !live() {
            return Err("changed".into());
        }
        tx.execute(
            "UPDATE local_holds SET phase='purging' WHERE id=?",
            [self.id],
        )?;
        tx.commit()?;
        // Never replay an interrupted deletion. A surviving file can still be restored.
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.grant.check_root()?;
        if rules(&tx)? != m.rules || !live() {
            return Err("revoked".into());
        }
        // The journal commit released the database lock. Recheck filesystem
        // exclusions and reject even a dangling entry at the original name.
        if !matches!(std::fs::symlink_metadata(&original), Err(e) if e.kind() == io::ErrorKind::NotFound)
            || (output && !leftovers::held_output(&tx, self.id, &m.name, &original, &m.rules)?)
            || (!registered
                && !output
                && eligible(&self.dir, &original, &m.rules, &f) != Some(kind))
        {
            return Err("conflict".into());
        }
        #[cfg(test)]
        interruption(5);
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        if unsafe {
            SetFileInformationByHandle(
                f.as_raw_handle(),
                FileDispositionInfo,
                std::ptr::from_ref(&info).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        drop(f);
        #[cfg(test)]
        interruption(6);
        if path.try_exists()? {
            return Err("unconfirmed".into());
        }
        tx.execute(
            "UPDATE local_holds SET phase='purged' WHERE id=? AND phase='purging'",
            [self.id],
        )?;
        tx.commit()?;
        Ok(())
    }
}
