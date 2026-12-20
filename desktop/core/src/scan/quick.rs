//! Metadata-only inventory. Based on rf-win folder size enumeration (THIRD_PARTY.md).
//! Never use these rows as file identities. No content handles or location stamps.
use super::*;
use std::sync::mpsc::{SyncSender, sync_channel};
const BATCH: usize = 512;
#[derive(Default)]
struct Batch {
    rows: Vec<(String, u64, &'static str)>,
    excluded: u64,
    offline: u64,
    links: u64,
    errors: u64,
}
fn walk(
    g: &Grant,
    dir: &Path,
    depth: u16,
    out: &SyncSender<Batch>,
    batch: &mut Batch,
) -> Result<()> {
    g.check()?;
    if depth > 128 {
        batch.errors += 1;
        return Ok(());
    }
    let mut listing = match Entries::open(dir) {
        Ok(l) => l,
        Err(e) if depth == 0 => return Err(e.into()),
        Err(_) => {
            batch.errors += 1;
            return Ok(());
        }
    };
    let rel = dir.strip_prefix(&g.root)?.to_str().ok_or("invalid path")?;
    let mut prefix = g.prefix.clone();
    if !rel.is_empty() {
        prefix.push_str(rel);
        prefix.push('\\');
    }
    while let Some(entry) = listing.next() {
        g.check()?;
        let Ok((name, attr)) = entry else {
            batch.errors += 1;
            continue;
        };
        let Some(name) = name.to_str() else {
            batch.errors += 1;
            continue;
        };
        if private(name) {
            batch.excluded += 1;
            continue;
        }
        if attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            batch.links += 1;
            continue;
        }
        if attr & BLOCK != 0 {
            batch.offline += 1;
            continue;
        }

        if !g.excludes.is_empty()
            && g.excludes
                .contains(&dir.join(name).to_string_lossy().to_lowercase())
        {
            batch.excluded += 1;
            continue;
        }
        if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
            let path = dir.join(name);
            // Keep each parent pinned against rename/reparse substitution while enumerating.
            let Ok(_pin) = open(&path, true) else {
                batch.errors += 1;
                continue;
            };
            walk(g, &path, depth + 1, out, batch)?;
            continue;
        }
        let bytes = listing.logical_size();
        let label = format!("{prefix}{name}");
        let relative = Path::new(&label[g.prefix.len()..]);
        let kind = crate::models::category(relative, bytes, category(relative));
        batch.rows.push((label, bytes, kind));
        if batch.rows.len() == BATCH {
            out.send(std::mem::take(batch))
                .map_err(|_| "index stopped")?;
        }
    }
    Ok(())
}

pub(super) fn insert_rows(
    tx: &rusqlite::Connection,
    id: i64,
    rows: &[(String, u64, &'static str)],
) -> Result<()> {
    const WIDTH: usize = 64;
    let sql = format!(
        "INSERT INTO entries(run,path,bytes,category) VALUES {}",
        vec!["(?,?,?,?)"; WIDTH].join(",")
    );
    let mut bulk = tx.prepare_cached(&sql)?;
    let mut single =
        tx.prepare_cached("INSERT INTO entries(run,path,bytes,category) VALUES(?,?,?,?)")?;
    let (chunks, tail) = rows.as_chunks::<WIDTH>();
    for chunk in chunks {
        let params = chunk
            .iter()
            .flat_map(|(label, bytes, kind)| -> [&dyn rusqlite::ToSql; 4] {
                [&id, label, bytes, kind]
            });
        bulk.execute(rusqlite::params_from_iter(params))?;
    }
    for (label, bytes, kind) in tail {
        single.execute(params![id, label, bytes, kind])?;
    }
    Ok(())
}

pub(super) fn index(
    g: &Grant,
    tx: &rusqlite::Transaction<'_>,
    summary: &mut Summary,
    mut progress: impl FnMut(&Summary),
) -> Result<()> {
    let roots = g.roots().collect::<Vec<_>>();
    // Bounded backpressure. Only the coordinator writes SQLite.
    for chunk in roots.chunks(4) {
        std::thread::scope(|scope| -> Result<()> {
            let (send, recv) = sync_channel(4);
            let mut tasks = Vec::new();
            for &root in chunk {
                let out = send.clone();
                tasks.push(scope.spawn(move || -> Result<()> {
                    let mut batch = Batch::default();
                    walk(root, &root.root, 0, &out, &mut batch)?;
                    out.send(batch).map_err(|_| "index stopped")?;
                    Ok(())
                }));
            }
            drop(send);
            for batch in recv {
                g.check()?;
                summary.excluded += batch.excluded;
                summary.links += batch.links;
                summary.offline += batch.offline;
                summary.errors += batch.errors;
                insert_rows(tx, summary.id, &batch.rows)?;
                summary.files += batch.rows.len() as u64;
                for (_, bytes, _) in batch.rows {
                    summary.bytes = summary.bytes.checked_add(bytes).ok_or("size overflow")?;
                }
                progress(summary);
            }
            for task in tasks {
                task.join().map_err(|_| "listing failed")??;
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
#[ignore = "release comparison with a sibling Vault checkout and verified Worker"]
fn vault_speed() -> Result<()> {
    use std::time::Instant;
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .canonicalize()?;
    let tmp = tempfile::tempdir_in(&base)?;
    let root = tmp.path();
    let path = base.join("release/witchup-file-worker.exe");
    let image = Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let legacy = base.join("../../Witchup-Vault").canonicalize()?;
    for i in 0..500 {
        let d = root.join(format!("dir-{i}"));
        fs::create_dir(&d)?;
        for j in 0..100 {
            fs::write(d.join(format!("example-{j}.txt")), [42; 128])?;
        }
    }
    for round in 0..6 {
        for mode in if round % 2 == 0 {
            ["old", "full", "quick", "list"]
        } else {
            ["list", "quick", "full", "old"]
        } {
            let state = tempfile::tempdir_in(&base)?;
            let t = Instant::now();
            if mode == "old" {
                let output = std::process::Command::new("python")
                    .args([
                        "-B",
                        "-c",
                        r#"
from witchup_vault.CDrive import collect
import time,sys,functools
from pathlib import Path
from witchup_vault import core, engine
core.DATA=Path(sys.argv[2])
core.history=functools.partial(engine.history,folder=core.DATA)
core.migrate=functools.partial(engine.migrate,folder=core.DATA)
start=time.perf_counter()
a=collect(sys.argv[1])['summary']
assert a[:2]==[6400000,50000] and a[7:]==[0,0],a
listing=time.perf_counter()-start
start=time.perf_counter()
data=core.scan(dict(disks=[sys.argv[1]],deep=False,flows=[],models=False,session=False,online=False),lambda _:None,lambda:False)
elapsed=time.perf_counter()-start
assert data['disks'][0]['summary'][:2]==a[:2]
print(round(listing*1000,2),"old_report_ms",round(elapsed*1000,2))
"#,
                    ])
                    .arg(root).arg(state.path())
                    .current_dir(&legacy)
                    .output()?;
                assert!(
                    output.status.success(),
                    "{:?}",
                    String::from_utf8_lossy(&output.stderr)
                );
                println!(
                    "round={round} {mode} ms={}",
                    String::from_utf8_lossy(&output.stdout).trim()
                );
                continue;
            }
            let grant = Grant::local(root, &[], false)?;
            if mode == "list" {
                let (send, recv) = sync_channel(128);
                let mut tail = Batch::default();
                walk(&grant, &grant.root, 0, &send, &mut tail)?;
                send.send(tail).unwrap();
                drop(send);

                assert_eq!(recv.iter().map(|b| b.rows.len()).sum::<usize>(), 50000);
            } else {
                let g = if mode == "quick" {
                    grant.quick()?
                } else {
                    grant
                };
                let summary = scan(state.path(), &image, &g, |_| {})?;
                assert_eq!(
                    (summary.files, summary.bytes, summary.errors),
                    (50000, 6400000, 0)
                );
                assert_eq!(summary.quick, mode == "quick");
            }
            println!(
                "round={round} {mode} ms={:.2}",
                t.elapsed().as_secs_f64() * 1000.
            );
        }
    }
    Ok(())
}

#[test]
fn quick_scopes_and_cancellation() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir()?;
    let excluded = a.path().join("skip");
    fs::create_dir(&excluded)?;
    fs::write(excluded.join("not-indexed"), [1])?;
    fs::create_dir(b.path().join(".ssh"))?;
    fs::write(b.path().join(".ssh/hidden"), [1])?;
    for root in [a.path(), b.path()] {
        fs::write(root.join("重复.txt"), b"abc")?;
    }
    let image = Image {
        digest: [0; 32],
        path: PathBuf::new(),
    };
    let make = || -> Result<Grant> {
        Grant::combine(
            vec![
                Grant::local(a.path(), std::slice::from_ref(&excluded), false)?,
                Grant::local(b.path(), &[], false)?,
            ],
            0,
        )?
        .quick()
    };
    assert!(Grant::local(a.path(), &[], true)?.quick().is_err());
    let first = scan(dir, &image, &make()?, |_| {})?;
    assert_eq!(
        (first.files, first.bytes, first.excluded, first.allocated),
        (2, 6, 2, None)
    );
    let rows = crate::page(dir, first.id, "", 0)?;
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|r| !r.duplicate && r.advice.is_none() && r.allocated.is_none())
    );
    assert_ne!(rows[0].path, rows[1].path);
    assert!(crate::history(dir)?[0].quick);
    let second = scan(dir, &image, &make()?, |_| {})?;
    assert_eq!(second.change.unwrap().added, 0);
    let g = make()?;
    assert!(
        scan(dir, &image, &g, |s| if s.files > 0 {
            g.revoke()
        })
        .is_err()
    );
    crate::recover(dir)?;
    assert_eq!(crate::page(dir, second.id, "", 0)?.len(), 2);
    Ok(())
}

#[test]
#[ignore = "reads nameless volume USN records, generates 50,000 files and requires the release worker"]
fn restart_speed() -> Result<()> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .canonicalize()?;
    let path = base.join("release/witchup-file-worker.exe");
    let image = Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let tmp = tempfile::tempdir_in(&base)?;
    let root = tmp.path();
    for i in 0..500 {
        let d = root.join(format!("dir-{i}"));
        fs::create_dir(&d)?;
        for j in 0..100 {
            fs::write(d.join(format!("{j}.txt")), [42; 128])?;
        }
    }
    for round in 0..6 {
        let state = tempfile::tempdir_in(&base)?;
        let control = tempfile::tempdir_in(&base)?;
        for phase in ["first", "unchanged", "changed"] {
            if phase == "changed" {
                fs::write(root.join("dir-1/0.txt"), [0; 17])?;
                fs::remove_file(root.join("dir-2/0.txt"))?;
                fs::write(root.join("dir-3/new.txt"), [1; 55])?;
                fs::rename(root.join("dir-4/1.txt"), root.join("dir-5/moved.txt"))?;
                fs::rename(root.join("dir-6"), root.join("renamed"))?;
            }
            let measure = |dir: &Path, journal: bool| -> Result<Summary> {
                let start = std::time::Instant::now();
                let g = Grant::local(root, &[], false)?.quick()?;
                let g = if journal { g.allow_journal() } else { g };
                let s = scan(dir, &image, &g, |_| {})?;
                println!(
                    "{round} {phase} journal={journal} {:.2} ms dirs={:?}",
                    start.elapsed().as_secs_f64() * 1000.,
                    s.journal_directories
                );
                Ok(s)
            };
            let (s, ordinary) = if round % 2 == 0 {
                (
                    measure(state.path(), true)?,
                    measure(control.path(), false)?,
                )
            } else {
                let ordinary = measure(control.path(), false)?;
                (measure(state.path(), true)?, ordinary)
            };
            assert_eq!(s.change, ordinary.change);
            assert_eq!(
                (s.files, s.bytes, s.errors),
                (50000, if phase == "changed" { 6399816 } else { 6400000 }, 0)
            );
            assert_eq!(
                s.journal_directories,
                Some(match phase {
                    "first" => 501,
                    "unchanged" => 0,
                    _ => 7,
                })
            );
            if phase != "first" {
                let change = s.change.as_ref().unwrap();
                assert_eq!(
                    (change.added, change.removed, change.resized),
                    if phase == "changed" {
                        (102, 102, 1)
                    } else {
                        (0, 0, 0)
                    }
                );
            }
            let read = |dir: &Path, id: i64| -> Result<Vec<(String, i64)>> {
                let db = inventory(dir)?;
                let mut stmt =
                    db.prepare("SELECT path,bytes FROM entries WHERE run=? ORDER BY path")?;
                Ok(stmt
                    .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?)
            };
            let fresh = tempfile::tempdir_in(&base)?;
            let reference = scan(
                fresh.path(),
                &image,
                &Grant::local(root, &[], false)?.quick()?,
                |_| {},
            )?;
            assert_eq!(read(state.path(), s.id)?, read(fresh.path(), reference.id)?);
        }
        fs::rename(root.join("renamed"), root.join("dir-6"))?;
        fs::rename(root.join("dir-5/moved.txt"), root.join("dir-4/1.txt"))?;
        fs::remove_file(root.join("dir-3/new.txt"))?;
        for i in [1, 2] {
            fs::write(root.join(format!("dir-{i}/0.txt")), [42; 128])?;
        }
    }
    Ok(())
}
