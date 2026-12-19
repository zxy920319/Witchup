//! Only explicit selections. Never enumerate link names outside the grants.
use super::*;

impl Selection {
    pub fn with_dependency_store(mut self, path: &Path) -> Result<Self> {
        let mut store = Self::finished(path, true)?;
        let folded = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        if folded(&store.root).starts_with(folded(&self.root))
            || folded(&self.root).starts_with(folded(&store.root))
        {
            return Err("select separate store".into());
        }
        self.store = Some(store.root);
        self._pins.append(&mut store._pins);
        Ok(self)
    }
}
#[derive(Default)]
pub(crate) struct Store {
    entries: BTreeMap<[u8; 24], Vec<PathBuf>>,
    seen: usize,
}
impl Store {
    pub(crate) fn collect(
        root: Option<&Path>,
        dir: &Path,
        live: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let mut store = Self::default();
        if let Some(path) = root {
            store.include(path, dir, live)?;
        }
        Ok(store)
    }
    pub(crate) fn include(
        &mut self,
        path: &Path,
        dir: &Path,
        live: &dyn Fn() -> bool,
    ) -> Result<()> {
        check_scope(dir, path, path)?;
        self.walk(path, 0, live)
    }
    fn walk(&mut self, root: &Path, depth: u8, live: &dyn Fn() -> bool) -> Result<()> {
        if depth > 64 || !live() {
            return Err("scope".into());
        }
        let _pin = open(root, true)?;
        for entry in fs::read_dir(root)? {
            self.seen += 1;
            if self.seen > 100_000 || (self.seen.is_multiple_of(128) && !live()) {
                return Err("store limit".into());
            }
            let e = entry?;
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            let m = e.metadata()?;
            if private(name) || m.file_attributes() & UNSAFE != 0 {
                continue;
            }
            if m.is_dir() {
                self.walk(&e.path(), depth + 1, live)?
            } else if let Ok(f) = open(&e.path(), false)
                && links(&f)? >= 2
            {
                self.entries.entry(id(&f)?).or_default().push(e.path());
            }
        }
        Ok(())
    }
    // The dependency parking API below still requires exactly two links.
    // Migration may materialize one independent destination when all original
    // names are pinned inside the separately selected, disjoint directories.
    pub(crate) fn pin_consumers(&self, source: &File, count: u32) -> Result<Vec<File>> {
        let key = id(source)?;
        let paths = self.entries.get(&key).ok_or("unselected consumer")?;
        if count < 2 || paths.len() + 1 != count as usize || count > 64 || links(source)? != count {
            return Err("unaccounted consumer".into());
        }
        let mut names = std::collections::BTreeSet::new();
        let mut pins = Vec::new();
        for path in paths {
            let parent = path.parent().ok_or("missing parent")?;
            pins.extend(local_directory(parent)?);
            if !names.insert((
                id(&open(parent, true)?)?,
                path.file_name().ok_or("missing name")?,
            )) {
                return Err("duplicate consumer".into());
            }
            let f = open(path, false)?;
            if id(&f)? != key || links(&f)? != count {
                return Err("changed consumer".into());
            }
            pins.push(f);
        }
        Ok(pins)
    }
    pub(crate) fn verify(&self, path: &Path, f: File) -> Result<(File, Vec<File>)> {
        let identity = id(&f)?;
        let [other] = self
            .entries
            .get(&identity)
            .ok_or("missing store alias")?
            .as_slice()
        else {
            return Err("ambiguous dependency".into());
        };
        drop(f);
        let mut pins = local_directory(other.parent().ok_or("store root")?)?;
        let cache = open(other, false)?;
        let local = open(path, false)?;
        if links(&cache)? != 2
            || links(&local)? != 2
            || id(&cache)? != identity
            || id(&local)? != identity
        {
            return Err("unbound alias".into());
        }
        pins.push(cache);
        Ok((local, pins))
    }
}
