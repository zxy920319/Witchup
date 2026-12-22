//! One-shot, read-only duplicate checking. The index supplies names, never file authority.
use super::*;
use crate::store;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::BTreeMap;

fn key(id: i64) -> [u8; 32] {
    Sha256::digest(format!("duplicate-roots-v1-{id}")).into()
}

// Preserve exclusions and collection type so a later check can reconstruct and
// compare the original scope. Never persist an open handle or consent.
pub(super) fn remember(db: &Connection, id: i64, grant: &Grant) -> Result<()> {
    let rules = grant
        .roots()
        .map(|g| (&g.excludes, g.collection))
        .collect::<Vec<_>>();
    let sealed = crate::coordinator::local_data(key(id), &serde_json::to_vec(&rules)?, true)?;
    db.execute(
        "INSERT INTO duplicate_roots VALUES(?,?)",
        params![id, sealed],
    )?;
    Ok(())
}

fn restore(dir: &Path, id: i64) -> Result<Grant> {
    let db = control(dir)?;
    let (expected,raw,quick):(Vec<u8>,Option<Vec<u8>>,bool)=db.query_row(
        "SELECT scope,sealed,policy=4 FROM baselines JOIN scan_policy USING(id) LEFT JOIN duplicate_roots USING(id) WHERE id=?",
        [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let ranges = store::ranges(dir, id)?;
    let rules: Vec<(Vec<PathBuf>, Option<bool>)> = match raw {
        Some(b) => serde_json::from_slice(&crate::coordinator::local_data(key(id), &b, false)?)?,
        None => vec![(vec![dir.to_owned()], None); ranges.len()],
    };
    if ranges.len() != rules.len() || ranges.is_empty() {
        return Err("missing scope".into());
    }
    let mut roots = vec![];
    for (name, (excludes, collection)) in ranges.iter().zip(rules) {
        let root = if ranges.len() == 1 {
            name.as_str()
        } else {
            name.split_once(" · ").ok_or("range")?.1
        };
        let mut g = Grant::local(Path::new(root), &excludes, true)?;
        g.collection = collection;
        roots.push(g);
    }
    let mut g = Grant::combine(roots, 0)?;
    // The metadata flag is part of the index identity, not this new content grant.
    g.quick = quick;
    if g.index_scope()? != expected || g.ranges() != ranges {
        return Err("changed scope".into());
    }
    g.quick = false;
    Ok(g)
}

struct Roots(BTreeMap<String, Grant>);
impl Roots {
    fn load(dir: &Path, id: i64) -> Result<Self> {
        let mut roots = BTreeMap::new();
        if id < 0 {
            let mut sources = BTreeMap::new();
            for label in store::ranges(dir, id)? {
                let name = label.split_once(" · ").ok_or("drive")?.0;
                let (source, key) = store::original(dir, id, name)?;
                if let std::collections::btree_map::Entry::Vacant(e) = sources.entry(source) {
                    e.insert(restore(dir, source)?);
                }
                let g = sources[&source]
                    .roots()
                    .find(|g| g.prefix.trim_end_matches('\\') == key)
                    .ok_or("missing drive")?;
                roots.insert(format!("{name}\\"), g.clone());
            }
        } else {
            let grant = restore(dir, id)?;
            for g in grant.roots() {
                roots.insert(g.prefix.clone(), g.clone());
            }
        }
        Ok(Self(roots))
    }
    fn resolve(&self, path: &str) -> Result<PathBuf> {
        let (g, tail) = self
            .0
            .iter()
            .find_map(|(prefix, g)| path.strip_prefix(prefix).map(|p| (g, p)))
            .ok_or("unknown range")?;
        if tail.contains(['/', ':'])
            || tail.split('\\').any(|p| {
                matches!(p, "" | "." | "..")
                    || p.ends_with([' ', '.'])
                    || private(p)
                    || p.chars().any(char::is_control)
            })
        {
            return Err("invalid path".into());
        }
        let full = g.root.join(tail);
        if !full.starts_with(&g.root)
            || g.excludes
                .iter()
                .any(|e| Path::new(&full.to_string_lossy().to_lowercase()).starts_with(e))
        {
            return Err("excluded".into());
        }
        Ok(full)
    }
    fn pin(&self, path: &str, bytes: u64) -> Result<(Vec<File>, PathBuf, File)> {
        let full = self.resolve(path)?;
        if category(&full) == "protected" {
            return Err("protected".into());
        }
        let pins = local_directory(full.parent().ok_or("missing parent")?)?;
        let file = open(&full, false)?;
        if links(&file)? != 1 || file.metadata()?.len() != bytes {
            return Err("changed or linked".into());
        }
        Ok((pins, full, file))
    }
}

#[derive(Clone, Copy, Default, Serialize, Debug)]
pub struct Stats {
    pub eligible: u64,
    pub checked: u64,
    pub read_bytes: u64,
    pub skipped: u64,
    pub groups: u64,
    pub matched: u64,
}
#[derive(Serialize)]
pub struct Member {
    pub entry: i64,
    pub path: String,
    pub bytes: u64,
    pub group: i64,
    pub copies: u64,
}
#[derive(Serialize)]
pub struct Page {
    pub stats: Stats,
    pub rows: Vec<Member>,
}
pub struct Report {
    db: Connection,
    id: i64,
    stats: Stats,
}
impl Report {
    pub fn page(&self, dir: &Path, offset: u64) -> Result<Page> {
        store::browse(dir, self.id, false, |_| Ok(()))?;
        let mut stmt = self.db.prepare(
            "SELECT entry,path,bytes,grp,copies FROM matches WHERE rowid>? ORDER BY rowid LIMIT 50",
        )?;
        let rows = stmt
            .query_map([offset], |r| {
                Ok(Member {
                    entry: r.get(0)?,
                    path: r.get(1)?,
                    bytes: r.get(2)?,
                    group: r.get(3)?,
                    copies: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Page {
            stats: self.stats,
            rows,
        })
    }
    pub fn locate(
        &self,
        dir: &Path,
        entry: i64,
        show: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<()> {
        let (path, bytes, stamp): (String, u64, Vec<u8>) = self.db.query_row(
            "SELECT path,bytes,stamp FROM matches WHERE entry=?",
            [entry],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let roots = Roots::load(dir, self.id)?;
        store::browse(dir, self.id, false, |tx| {
            tx.query_row(
                "SELECT 1 FROM entries WHERE run=? AND path=? AND bytes=?",
                params![self.id, path, bytes],
                |_| Ok(()),
            )?;
            let (_pins, full, file) = roots.pin(&path, bytes)?;
            if location_stamp(&file, &path)?[..] != stamp {
                return Err("changed".into());
            }
            show(&full)
        })
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub id: i64,
    pub models: bool,
    pub folder: String,
    pub minimum: u64,
}

pub fn check(
    dir: &Path,
    image: &Image,
    q: &Filter,
    stop: Arc<AtomicBool>,
    confirm: impl FnOnce(&str) -> bool,
    mut progress: impl FnMut(Stats),
) -> Result<Option<Report>> {
    if ![0, 1, 4, 16, 64, 100, 512].contains(&q.minimum)
        || q.folder.len() > 131072
        || (!q.folder.is_empty()
            && (q.folder.contains([':', '/'])
                || q.folder
                    .split('\\')
                    .any(|p| matches!(p, "" | "." | "..") || p.chars().any(char::is_control))))
    {
        return Err("invalid scope".into());
    }
    let id = q.id;
    let roots = Roots::load(dir, id)?;
    let prefix = if q.folder.is_empty() {
        String::new()
    } else {
        format!("{}\\", q.folder)
    };
    let ranges = store::ranges(dir, id)?;
    let description = format!(
        "仅本次读取相同大小的候选文件并在本机核对内容？\n{}\n范围：{}\n{}，至少 {} MiB，跳过空文件、硬链接、受保护和不可读项目。不会修改文件。",
        ranges.join("\n"),
        if prefix.is_empty() {
            "全部盘点位置"
        } else {
            &q.folder
        },
        if q.models {
            "仅模型候选"
        } else {
            "全部类型"
        },
        q.minimum
    );
    let live = || !stop.load(Ordering::Acquire);
    if !live() || !confirm(&description) || !live() {
        return Ok(None);
    }
    // An unnamed SQLite file is private to this report and deleted on close.
    // Keep only a single pending path in memory, even for millions of equal sizes.
    let mut db = Connection::open("")?;
    let cancelled = stop.clone();
    db.progress_handler(10000, Some(move || cancelled.load(Ordering::Acquire)));
    db.execute_batch("CREATE TABLE verified(path TEXT,bytes INTEGER,stamp BLOB,digest BLOB)")?;
    let write = db.transaction()?;
    let mut stats = Stats::default();
    store::browse(dir, id, false, |tx| {
        let cancelled = stop.clone();
        tx.progress_handler(10000, Some(move || cancelled.load(Ordering::Acquire)));
        let mut stmt = tx.prepare(
            "SELECT path,bytes FROM entries WHERE run=?1 AND bytes>=?2 AND category!='protected'
            AND (?3=0 OR category IN ('model','model_partial','model_disabled','model_blob'))
            AND (?4='' OR instr(path,?4)=1) ORDER BY bytes DESC",
        )?;
        let mut rows = stmt.query(params![id, (q.minimum << 20).max(1), q.models, prefix])?;
        let mut insert = write.prepare("INSERT INTO verified VALUES(?,?,?,?)")?;
        let mut worker = None;
        let mut previous = None;
        let mut same = false;
        while let Some(row) = rows.next()? {
            if !live() {
                return Err("cancelled".into());
            }
            let path: String = row.get(0)?;
            let bytes: u64 = row.get(1)?;
            stats.eligible += 1;
            let Some((first, n)) = previous.take() else {
                previous = Some((path, bytes));
                continue;
            };
            if n != bytes {
                previous = Some((path, bytes));
                same = false;
                continue;
            }
            // On the second equal size include the first file. Each later file runs once.
            for path in (!same)
                .then_some(first)
                .into_iter()
                .chain(std::iter::once(path.clone()))
            {
                let Ok((_pins, _full, file)) = roots.pin(&path, bytes) else {
                    stats.skipped += 1;
                    continue;
                };
                if worker.is_none() {
                    worker = Some(Worker::spawn(&image.path, image.digest, |_| Ok(()))?)
                }
                let reply = worker.as_mut().unwrap().inspect_candidate(
                    Request {
                        job: id.unsigned_abs(),
                        sequence: stats.checked + 1,
                        hash: true,
                    },
                    &file,
                    live,
                )?;
                if reply.logical != bytes || !live() {
                    return Err("file changed or cancelled".into());
                }
                let stamp = location_stamp(&file, &path)?;
                insert.execute(params![
                    path,
                    bytes,
                    stamp.as_slice(),
                    reply.digest.ok_or("incomplete hash")?.as_slice()
                ])?;
                stats.checked += 1;
                stats.read_bytes += bytes;
                progress(stats);
            }
            previous = Some((path, bytes));
            same = true;
        }
        Ok(())
    })?;
    write.execute_batch("CREATE TABLE matches AS SELECT entry,path,bytes,stamp,copies,dense_rank() OVER(ORDER BY bytes DESC,digest) AS grp FROM
        (SELECT rowid AS entry,*,count(*) OVER(PARTITION BY bytes,digest) AS copies FROM verified)
        WHERE copies>1 ORDER BY bytes DESC,digest,path;
        CREATE UNIQUE INDEX member ON matches(entry);DROP TABLE verified;")?;
    (stats.groups, stats.matched) = write.query_row(
        "SELECT coalesce(max(grp),0),count(*) FROM matches",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    write.commit()?;
    if !live() {
        return Ok(None);
    }
    Ok(Some(Report { db, id, stats }))
}
