//! Aggregate-only reconciliation. Pending entries are never instructions to
//! retry, reconnect or re-enable an old permission. No keys or payloads in IPC.
use super::*;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Review {
    pub records: usize,
    pub archived: usize,
    pub pending: usize,
    pub reasons: BTreeMap<&'static str, usize>,
    pub domains: BTreeMap<String, (usize, usize)>,
}

impl Stage {
    pub fn reconcile(&self, expected: &Manifest, live: impl Fn() -> bool) -> Result<Review> {
        if !live() || self.manifest()? != *expected {
            return Err("stale manifest".into());
        }
        let mut reasons = BTreeMap::new();
        let mut query=self.0.prepare("SELECT domain,CASE WHEN domain IN ('D18','D14') THEN payload END FROM staged WHERE state='pending'")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            if !live() {
                return Err("revoked".into());
            }
            let code = match row.get::<_, String>(0)?.as_str() {
                "D04" => "hold_item",
                "D10" => "unknown_job",
                "D11" => "scope",
                "D12" => "encrypted_batch",
                "D13" => "device",
                "D14" => {
                    let v: serde_json::Value = serde_json::from_slice(row.get_ref(1)?.as_blob()?)?;
                    if v[8] != 0 {
                        return Err("unexpected sent event".into());
                    }
                    if v[6] == "revoked" {
                        "revoked_event"
                    } else {
                        "unsent_event"
                    }
                }
                "D16" => "model",
                "D18" => {
                    let v: serde_json::Value = serde_json::from_slice(row.get_ref(1)?.as_blob()?)?;
                    let fields = v.as_array().ok_or("invalid ledger")?;
                    match fields.len() {
                        3 if fields[2] == "pending_ack" => "pending_ack",
                        3 if fields[2] == "unknown" => "unknown_review",
                        6 if fields[4] != "closed" => "unknown_execution",
                        _ => return Err("ambiguous ledger".into()),
                    }
                }
                "D19" => "checkout",
                "D20" => "unknown_close",
                "D21" => "home",
                _ => return Err("unmapped state".into()),
            };
            *reasons.entry(code).or_insert(0) += 1;
        }
        let pending = self.pending()?;
        let records = self.count()?;
        if reasons.values().sum::<usize>() != pending || !live() || self.manifest()? != *expected {
            return Err("unbalanced review".into());
        }
        Ok(Review {
            records,
            archived: records.checked_sub(pending).ok_or("invalid count")?,
            pending,
            reasons,
            domains: expected.counts.clone(),
        })
    }
}

// Only closed, standalone backups selected by the native file chooser.
// No discovery, WAL replay, origin activation, DPAPI decryption or disk export.
fn classify(name: &str, internal: bool) -> Result<(Kind, bool)> {
    use Kind::*;
    Ok(match name {
        "settings.json" => (Settings, false),
        "known_runtime.json" => (KnownRuntime, false),
        "scopes.json" => (Scopes, false),
        "bench.json" => (Bench, false),
        "worktree-inventory-v1.json" => (Trees, false),
        "jobs.json" => (Jobs, false),
        "win32-x64.json" => (Manifest, false),
        "home.json" => (Home, false),
        "job.json" => (Development, false),
        "timeline.sqlite" => (Timeline, true),
        "actions.db" => (Actions, true),
        "activity.sqlite" => (Activity, true),
        "executions.sqlite" => (if internal { Internal } else { Public }, true),
        "reviews.sqlite" => (
            if internal {
                InternalReviews
            } else {
                PublicReviews
            },
            true,
        ),
        _ => return Err("unsupported backup".into()),
    })
}

fn standalone(path: &Path, mut f: &File) -> Result<()> {
    let mut header = [0u8; 20];
    f.read_exact(&mut header)?;
    if &header[..16] != b"SQLite format 3\0" || header[18..] != [1, 1] {
        return Err("need standalone sqlite copy".into());
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut side = path.as_os_str().to_owned();
        side.push(suffix);
        if !matches!(std::fs::symlink_metadata(side),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Err("sidecar".into());
        }
    }
    Ok(())
}

pub fn review_backups(
    paths: &[PathBuf],
    internal: bool,
    live: impl Fn() -> bool,
) -> Result<Review> {
    if paths.is_empty() || paths.len() > 16 || !live() {
        return Err("backup selection".into());
    }
    let mut pins = Vec::new();
    let mut selected = BTreeMap::new();
    let mut remaining = 64 * 1024 * 1024u64;
    for path in paths {
        if !live()
            || path
                .components()
                .any(|c| crate::scan::private(&c.as_os_str().to_string_lossy()))
        {
            return Err("private source".into());
        }
        let name = path.file_name().and_then(|n| n.to_str()).ok_or("name")?;
        let (kind, db) = classify(name, internal)?;
        pins.extend(crate::scan::local_directory(
            path.parent().ok_or("parent")?,
        )?);
        let parent = path.parent().ok_or("parent")?.canonicalize()?;
        if parent
            .components()
            .any(|c| crate::scan::private(&c.as_os_str().to_string_lossy()))
        {
            return Err("private source".into());
        }
        let file = crate::scan::open(path, false)?;
        if crate::scan::links(&file)? != 1 {
            return Err("shared backup".into());
        }
        crate::file_checks::single_stream(path)?;
        remaining = remaining
            .checked_sub(file.metadata()?.len())
            .ok_or("size limit")?;
        if db {
            standalone(path, &file)?
        }
        if selected.insert(name, (path, kind)).is_some() {
            return Err("duplicate backup name".into());
        }
        pins.push(file);
    }
    let mut stage = Stage::create()?;
    let mut freeze = Freeze::default();
    let mut total = 0;
    for (i, (path, kind)) in selected.values().enumerate() {
        // Ordinals are local to this disposable rehearsal and never persisted.
        let origin = [(i + 1) as u8; 16];
        let count = stage.import(&mut freeze, path, origin, *kind, &live)?;
        if !count.balanced() || count.failed != 0 || count.duplicate != 0 {
            return Err("source conflict".into());
        }
        total += count.source;
    }
    let manifest = stage.manifest()?;
    for _ in 0..2 {
        stage = stage.restore_copy(&manifest, &live)?;
        let mut duplicates = 0;
        for (i, (path, kind)) in selected.values().enumerate() {
            let count = stage.import(&mut freeze, path, [(i + 1) as u8; 16], *kind, &live)?;
            if !count.balanced() || count.source != count.duplicate {
                return Err("not idempotent".into());
            }
            duplicates += count.duplicate;
        }
        if duplicates != total || stage.count()? != total {
            return Err("count changed".into());
        }
    }
    stage.reconcile(&manifest, live)
}

#[test]
fn selected_backups_are_inactive_and_aggregate_only() -> Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("reviews.sqlite");
    let jobs = tmp.path().join("jobs.json");
    fs::write(
        &jobs,
        br#"{"running":{"id":"running","mode":"full","state":"running"}}"#,
    )?;
    let db = Connection::open(&path)?;
    db.execute_batch("CREATE TABLE reviews(id TEXT PRIMARY KEY,version TEXT,report TEXT,delivered INTEGER);
    INSERT INTO reviews VALUES ('secret-id','v1','secret-report',0),('done','v1',NULL,1),('unknown','v1',NULL,0);")?;
    drop(db);
    let source = fs::read(&path)?;
    let mut files = [path.clone(), jobs];
    let report = review_backups(&files, false, || true)?;
    assert_eq!((report.records, report.archived, report.pending), (4, 1, 3));
    assert_eq!(report.reasons["pending_ack"], 1);
    assert_eq!(report.reasons["unknown_review"], 1);
    assert_eq!(report.reasons["unknown_job"], 1);
    assert!(!serde_json::to_string(&report)?.contains("secret"));
    files.reverse();
    assert_eq!(report, review_backups(&files, true, || true)?);
    let steps = std::cell::Cell::new(0);
    assert!(
        review_backups(&files, false, || {
            steps.set(steps.get() + 1);
            steps.get() < 9
        })
        .is_err()
    );
    assert!(review_backups(&[path.clone(), path.clone()], false, || true).is_err());
    assert!(review_backups(&[tmp.path().join("credentials.json")], false, || true).is_err());
    fs::write(tmp.path().join("reviews.sqlite-wal"), b"busy")?;
    assert!(review_backups(&files, false, || true).is_err());
    assert_eq!(fs::read(path)?, source);
    Ok(())
}
