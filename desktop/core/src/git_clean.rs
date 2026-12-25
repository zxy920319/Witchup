//! Match the exact index tree to the commit before comparing any working files.
//! Only simple byte-preserving checkouts qualify. Filters and conversions fail closed.
use super::*;

#[derive(Default)]
struct Tree {
    children: BTreeMap<String, Tree>,
    leaves: BTreeMap<String, Vec<u8>>,
}
impl Tree {
    fn hash(mut self) -> Result<[u8; 20]> {
        for (name, child) in self.children {
            if self.leaves.contains_key(&name) {
                return Err("duplicate path".into());
            }
            let mut item = format!("40000 {name}\0").into_bytes();
            item.extend(child.hash()?);
            // Git compares a directory name as if it ended in '/'.
            self.leaves.insert(format!("{name}/"), item);
        }
        let body: Vec<u8> = self.leaves.into_values().flatten().collect();
        let mut bytes = format!("tree {}\0", body.len()).into_bytes();
        bytes.extend(body);
        checksum(&bytes)
    }
}
pub(in crate::review::dependencies) type Expected = BTreeMap<PathBuf, Option<[u8; 32]>>;
pub(in crate::review::dependencies) fn clean(
    repo: &Path,
    admin: &Path,
    head: &str,
    live: &dyn Fn() -> bool,
    nested: bool,
) -> Result<Expected> {
    let mut packs = None;
    let commit = object(repo, head, "commit", &mut packs)?;
    let tree = commit
        .split(|b| *b == b'\n')
        .next()
        .and_then(|l| l.strip_prefix(b"tree "))
        .ok_or("commit")?;
    let index = exclusive(&admin.join("index"))?;
    if links(&index)? != 1 || index.metadata()?.len() > 16 * 1024 * 1024 {
        return Err("unsupported index".into());
    }
    let mut bytes = Vec::new();
    index.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    let mut root = Tree::default();
    let mut entries = Vec::new();
    let mut expected = BTreeMap::new();
    inspect_index(&bytes, ".git", ".gitmodules", |name, mode, hash| {
        if !live()
            || name.len() > 4096
            || name.split('/').count() > 64
            || !(nested && (name == ".wumode/project.yaml" || name == ".witchup/project.yaml"))
                && name
                    .split('/')
                    .any(|p| private(p) || p.eq_ignore_ascii_case(".gitmodules"))
        {
            return Err("protected or cancelled".into());
        }
        let mut node = &mut root;
        let mut parent = PathBuf::new();
        let mut parts = name.split('/').peekable();
        while let Some(p) = parts.next() {
            parent.push(p);
            if parts.peek().is_none() {
                let mut item = format!("{mode:o} {p}\0").into_bytes();
                item.extend(hash);
                if node.leaves.insert(p.to_owned(), item).is_some() {
                    return Err("duplicate".into());
                }
                entries.push((parent, hex(hash)));
                break;
            }
            if expected.len() >= 256 {
                return Err("directory watch limit".into());
            }
            expected.insert(parent.clone(), None);
            node = node.children.entry(p.to_owned()).or_default();
        }
        Ok(())
    })?;
    if tree != hex(&root.hash()?).as_bytes() {
        return Err("staged changes".into());
    }
    let mut budget = 256usize * 1024 * 1024;
    for (name, hash) in entries {
        if !live() {
            return Err("revoked".into());
        }
        let bytes = object(repo, &hash, "blob", &mut packs)?;
        budget = budget
            .checked_sub(bytes.len())
            .ok_or("checkout too large")?;
        if expected
            .insert(name, Some(Sha256::digest(bytes).into()))
            .is_some()
        {
            return Err("ambiguous path".into());
        }
    }
    Ok(expected)
}
