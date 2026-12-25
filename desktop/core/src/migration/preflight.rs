//! Explicit legacy data directories only. Never enumerate a home directory.
//! All snapshots, staging and restoration stay in memory. No activation API.
use super::{Counts, Freeze, Kind, PhysicalId, Stage, permitted};
use crate::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    os::windows::io::AsRawHandle,
    path::PathBuf,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
};

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Role {
    Vault,
    Public,
    Internal,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    role: Role,
    root: PathBuf,
    #[serde(default)]
    hold: Option<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    sources: Vec<Source>,
    exclusions: Vec<PathBuf>,
    #[serde(default)]
    review: Option<PathBuf>,
    #[serde(default, deserialize_with = "checkpoint")]
    expected_checkpoint: Option<String>,
}
fn checkpoint<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    let value = String::deserialize(d)?;
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(serde::de::Error::custom("invalid checkpoint"));
    }
    Ok(Some(value.to_ascii_lowercase()))
}
#[derive(Serialize)]
struct Report {
    checkpoint: String,
    matches_checkpoint: Option<bool>,
    holds: Holds,
    roots: usize,
    aliases: usize,
    databases: usize,
    files: usize,
    missing: usize,
    rows: usize,
    archived: usize,
    duplicate: usize,
    pending: usize,
    failed: usize,
    domains: BTreeMap<String, (usize, usize)>,
    restore_verified: bool,
    cutover: bool,
}
#[derive(Default, Serialize)]
struct Holds {
    verified: usize,
    missing: usize,
    changed: usize,
    unexpected: usize,
    unchecked: usize,
}

// Only an explicitly selected flat legacy hold may be inspected. Never join
// an arbitrary path from the archive or follow a reparse point.
fn reconcile_hold(
    db: &rusqlite::Connection,
    root: Option<&PathBuf>,
    excluded: &[PathBuf],
    report: &mut Holds,
) -> Result<()> {
    use super::{HoldStatus, folded, inspect_hold};
    use std::collections::BTreeSet;
    let Some(root) = root else {
        report.unchecked += db.query_row("SELECT COUNT(*) FROM vault", [], |row| {
            row.get::<_, usize>(0)
        })?;
        return Ok(());
    };
    let allowed = |path: &std::path::Path| -> Result<()> {
        let p = folded(path)?;
        if excluded
            .iter()
            .any(|e| p.starts_with(e) || e.starts_with(&p))
        {
            return Err("excluded hold".into());
        }
        Ok(())
    };
    allowed(root)?;
    let _pins = crate::scan::local_directory(root)?;
    allowed(&root.canonicalize()?)?;
    let mut names = BTreeSet::new();
    for entry in std::fs::read_dir(root)? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|_| "invalid name")?;
        if !names.insert(name.to_lowercase()) {
            return Err("ambiguous hold".into());
        }
    }
    let mut expected = BTreeSet::new();
    let mut stmt = db.prepare("SELECT location,bytes,hash FROM vault")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let key = name.to_lowercase();
        if !expected.insert(key.clone()) {
            return Err("duplicate hold locator".into());
        }
        if !names.remove(&key) {
            report.missing += 1;
            continue;
        }
        match inspect_hold(root, &name, row.get(1)?, &row.get::<_, String>(2)?)? {
            HoldStatus::Verified => report.verified += 1,
            HoldStatus::Missing => report.missing += 1,
            HoldStatus::Changed => report.changed += 1,
            _ => return Err("unsafe hold".into()),
        }
    }
    report.unexpected += names.len();
    Ok(())
}
#[derive(Debug)]
struct WriterBusy;
impl std::fmt::Display for WriterBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("legacy writer may be active")
    }
}
impl std::error::Error for WriterBusy {}

// Vault holds writer.lock open for append for the lifetime of serve().
// The scanner's read-only handle denies sharing with writers. Drop it
// immediately so this observation never becomes a migration lease.
fn check_writer(path: &std::path::Path) -> Result<()> {
    match crate::scan::open(path, false) {
        Ok(file) if crate::scan::links(&file)? == 1 => Ok(()),
        Err(e) if e.raw_os_error() == Some(2) => Ok(()),
        Err(e) if e.raw_os_error() == Some(32) => Err(WriterBusy.into()),
        _ => Err("cannot verify writer".into()),
    }
}
impl Role {
    fn files(self) -> Vec<(&'static str, Kind)> {
        use Kind::*;
        match self {
            Self::Vault => vec![
                ("timeline.sqlite", Timeline),
                ("actions.db", Actions),
                ("activity.sqlite", Activity),
                ("settings.json", Settings),
                ("known_runtime.json", KnownRuntime),
                ("scopes.json", Scopes),
                ("bench.json", Bench),
                ("worktree-inventory-v1.json", Trees),
                ("jobs.json", Jobs),
            ],
            Self::Public | Self::Internal => vec![
                (
                    "executions.sqlite",
                    if self == Self::Public {
                        Public
                    } else {
                        Internal
                    },
                ),
                (
                    "reviews.sqlite",
                    if self == Self::Public {
                        PublicReviews
                    } else {
                        InternalReviews
                    },
                ),
                ("installation.json", Installation),
                ("providers.json", Provider),
                ("win32-x64.json", Manifest),
                ("job.json", Development),
                ("home.json", Home),
            ],
        }
    }
}

fn probe(plan: Plan) -> Result<Report> {
    if !(1..=8).contains(&plan.sources.len()) || plan.exclusions.len() > 64 {
        return Err("invalid plan".into());
    }
    let mut freeze = Freeze::with_exclusions(&plan.exclusions)?;
    let mut stage = Stage::create()?;
    let mut roots = BTreeMap::<PhysicalId, (Role, Option<PathBuf>)>::new();
    let mut holds = Holds::default();
    let mut pins = Vec::new();
    let mut identities = Vec::new();
    let mut writers = Vec::new();
    let mut missing = 0;
    let mut inputs = Vec::new();
    for source in &plan.sources {
        let path = &source.root;
        if !path.is_absolute() || !permitted(path, &freeze.excluded) {
            return Err("excluded".into());
        }
        let handles = crate::scan::local_directory(path)?;
        if !permitted(&path.canonicalize()?, &freeze.excluded) {
            return Err("excluded".into());
        }
        let mut id = FILE_ID_INFO::default();
        let dir = handles.last().ok_or("empty")?;
        if unsafe {
            GetFileInformationByHandleEx(
                dir.as_raw_handle(),
                FileIdInfo,
                std::ptr::from_mut(&mut id).cast(),
                std::mem::size_of_val(&id) as u32,
            )
        } == 0
        {
            return Err("unknown directory".into());
        }
        let key = (id.VolumeSerialNumber, id.FileId.Identifier);
        identities.push(key);
        if let Some(root) = &source.hold
            && (source.role != Role::Vault
                || root.parent() != Some(path.as_path())
                || !matches!(
                    root.file_name().and_then(|v| v.to_str()),
                    Some(".wumode-vault-hold" | ".witchup-vault-hold" | ".disksense-hold")
                ))
        {
            return Err("unbound hold".into());
        }
        let selection = (source.role, source.hold.clone());
        if let Some(previous) = roots.insert(key, selection.clone()) {
            if previous != selection {
                return Err("conflicting roles".into());
            }
            continue;
        }
        pins.push(handles);
        if source.role == Role::Vault {
            let lock = path.join("writer.lock");
            if !permitted(&lock, &freeze.excluded) {
                return Err("excluded writer".into());
            }
            check_writer(&lock)?;
            writers.push(lock);
        }
        let before = inputs.len();
        for (name, kind) in source.role.files() {
            let file = path.join(name);
            if !permitted(&file, &freeze.excluded) {
                return Err("excluded".into());
            }
            match std::fs::symlink_metadata(&file) {
                Ok(_) => inputs.push((file, kind)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if name == "actions.db" && source.hold.is_some() {
                        return Err("missing hold manifest".into());
                    }
                    missing += 1
                }
                Err(e) => return Err(e.into()),
            }
        }
        if inputs.len() == before {
            return Err("no known input".into());
        }
    }
    if let Some(review) = &plan.review {
        if !plan
            .sources
            .iter()
            .any(|s| s.role == Role::Vault && Some(s.root.as_path()) == review.parent())
        {
            return Err("unbound journal".into());
        }
        inputs.push((review.clone(), Kind::Review))
    }
    let mut totals = Counts::default();
    for (i, (path, kind)) in inputs.iter().enumerate() {
        let origin = ((i + 1) as u128).to_le_bytes();
        let c = stage.import(&mut freeze, path, origin, *kind, || true)?;
        if matches!(kind, Kind::Actions) {
            let source = plan
                .sources
                .iter()
                .find(|s| Some(s.root.as_path()) == path.parent())
                .ok_or("missing source")?;
            let excluded = freeze.excluded.clone();
            reconcile_hold(
                freeze.snapshot(path, origin)?,
                source.hold.as_ref(),
                &excluded,
                &mut holds,
            )?;
        }
        if !c.balanced() {
            return Err("unexplained counts".into());
        }
        totals.source += c.source;
        totals.imported += c.imported;
        totals.pending += c.pending;
        totals.duplicate += c.duplicate;
        totals.failed += c.failed;
    }
    let manifest = stage.manifest()?;
    if !totals.balanced()
        || stage.count()? != totals.imported + totals.pending
        || stage.pending()? != totals.pending
    {
        return Err("inconsistent stage".into());
    }
    let restored = stage.restore_copy(&manifest, || true)?;
    if restored.manifest()? != manifest {
        return Err("unverified restore".into());
    }
    for lock in writers {
        check_writer(&lock)?;
    }
    // Include empty inputs and physical root identity, even when the row counts
    // and staged data are identical. Never emit source paths or record keys.
    let evidence = serde_json::to_vec(&(
        "witchup-preflight-v1",
        &plan.sources,
        &plan.review,
        &plan.exclusions,
        identities,
        inputs.iter().map(|(path, _)| path).collect::<Vec<_>>(),
        manifest.digest,
        &holds,
        totals.failed,
        totals.duplicate,
    ))?;
    let checkpoint = format!("{:x}", Sha256::digest(evidence));
    Ok(Report {
        matches_checkpoint: plan
            .expected_checkpoint
            .map(|expected| expected == checkpoint),
        checkpoint,
        holds,
        roots: roots.len(),
        aliases: plan.sources.len() - roots.len(),
        databases: freeze.physical_count(),
        files: inputs.len(),
        missing,
        rows: totals.source,
        archived: totals.imported,
        duplicate: totals.duplicate,
        pending: totals.pending,
        failed: totals.failed,
        domains: manifest.counts,
        restore_verified: true,
        cutover: false,
    })
}
fn read(input: impl Read) -> Result<Report> {
    let mut bytes = Vec::new();
    input.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err("oversize".into());
    }
    crate::unique::check(&bytes)?;
    probe(serde_json::from_slice(&bytes)?)
}
pub fn run() -> i32 {
    let mut out = std::io::stdout().lock();
    match read(std::io::stdin().lock()) {
        Ok(report) => {
            if serde_json::to_writer(&mut out, &report).is_err() || writeln!(out).is_err() {
                return 31;
            }
            if report.matches_checkpoint == Some(false) {
                return 32;
            }
            let h = &report.holds;
            if report.pending
                + report.failed
                + report.missing
                + h.missing
                + h.changed
                + h.unexpected
                + h.unchecked
                > 0
            {
                30
            } else {
                0
            }
        }
        Err(error) if error.is::<WriterBusy>() => {
            let _ = writeln!(
                out,
                "{}",
                serde_json::json!({"cutover":false,"error":"legacy_writer_busy"})
            );
            33
        }
        Err(_) => {
            let _ = writeln!(
                out,
                "{}",
                serde_json::json!({"cutover":false,"error":"verify_selection_exclusions_or_source_integrity"})
            );
            31
        }
    }
}
#[test]
fn missing_changed_and_extra_holds_stay_in_place() -> Result<()> {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir()?;
    let root = temp.path().join(".wumode-vault-hold");
    std::fs::create_dir(&root)?;
    let db = rusqlite::Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE vault(location TEXT,bytes INTEGER,hash TEXT)")?;
    let digest = format!("{:x}", Sha256::digest(b"original"));
    db.execute(
        "INSERT INTO vault VALUES ('missing',8,?1),('changed',8,?1),('same',8,?1)",
        [&digest],
    )?;
    std::fs::write(root.join("changed"), b"modified")?;
    std::fs::write(root.join("same"), b"original")?;
    std::fs::write(root.join("unlisted"), b"other")?;
    let mut report = Holds::default();
    reconcile_hold(&db, Some(&root), &[], &mut report)?;
    assert_eq!(
        (
            report.verified,
            report.changed,
            report.missing,
            report.unexpected
        ),
        (1, 1, 1, 1)
    );
    let excluded = super::folded(&root)?;
    assert!(reconcile_hold(&db, Some(&root), &[excluded], &mut Holds::default()).is_err());
    db.execute("INSERT INTO vault VALUES ('same',8,?1)", [&digest])?;
    assert!(reconcile_hold(&db, Some(&root), &[], &mut Holds::default()).is_err());
    assert_eq!(std::fs::read(root.join("changed"))?, b"modified");
    assert_eq!(std::fs::read(root.join("unlisted"))?, b"other");
    Ok(())
}
#[test]
fn checkpoint_binds_selection_and_rejects_malformed_resume() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut plan =
        serde_json::json!({"sources":[{"role":"vault","root":temp.path()}],"exclusions":[]});
    std::fs::write(temp.path().join("jobs.json"), b"{}")?;
    let run = |p: &serde_json::Value| read(p.to_string().as_bytes());
    let initial = run(&plan)?;
    assert_eq!(initial.matches_checkpoint, None);
    for bad in [
        serde_json::Value::Null,
        serde_json::json!("x".repeat(64)),
        serde_json::json!(""),
    ] {
        plan["expected_checkpoint"] = bad;
        assert!(run(&plan).is_err());
    }
    plan["expected_checkpoint"] = initial.checkpoint.into();
    assert_eq!(run(&plan)?.matches_checkpoint, Some(true));
    let alias = plan["sources"][0].clone();
    plan["sources"].as_array_mut().unwrap().push(alias);
    let changed = run(&plan)?;
    assert_eq!(changed.matches_checkpoint, Some(false));
    assert!(!changed.cutover);
    Ok(())
}
#[test]
fn repeated_roots_are_one_snapshot_and_conflicts_are_rejected() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let p = temp.path();
    let jobs = p.join("jobs.json");
    let bytes =
        br#"{"job":{"id":"job","mode":"full","state":"running","message":"private-marker"}}"#;
    std::fs::write(&jobs, bytes)?;
    let plan = |role: &str, exclusions: Vec<PathBuf>| {
        serde_json::to_vec(&serde_json::json!({"sources":[{"role":"vault","root":p},{"role":role,"root":p}],"exclusions":exclusions})).unwrap()
    };
    let report = read(plan("vault", vec![]).as_slice())?;
    assert_eq!(
        (report.roots, report.aliases, report.pending, report.files),
        (1, 1, 1, 1)
    );
    assert!(report.restore_verified && !report.cutover);
    assert!(!serde_json::to_string(&report)?.contains("private-marker"));
    assert!(read(plan("internal", vec![]).as_slice()).is_err());
    assert!(read(plan("vault", vec![p.to_owned()]).as_slice()).is_err());
    assert_eq!(std::fs::read(jobs)?, bytes);
    Ok(())
}
