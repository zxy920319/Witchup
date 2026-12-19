//! Explicit legacy data directories only. Never enumerate a home directory.
//! All snapshots, staging and restoration stay in memory. No activation API.
use super::{Counts, Freeze, Kind, PhysicalId, Stage, permitted};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    os::windows::io::AsRawHandle,
    path::PathBuf,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
};

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Role {
    Vault,
    Public,
    Internal,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    role: Role,
    root: PathBuf,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    sources: Vec<Source>,
    exclusions: Vec<PathBuf>,
    #[serde(default)]
    review: Option<PathBuf>,
}
#[derive(Serialize)]
struct Report {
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
    let mut roots = BTreeMap::<PhysicalId, Role>::new();
    let mut pins = Vec::new();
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
        if let Some(role) = roots.insert(key, source.role) {
            if role != source.role {
                return Err("conflicting roles".into());
            }
            continue;
        }
        pins.push(handles);
        let before = inputs.len();
        for (name, kind) in source.role.files() {
            let file = path.join(name);
            if !permitted(&file, &freeze.excluded) {
                return Err("excluded".into());
            }
            match std::fs::symlink_metadata(&file) {
                Ok(_) => inputs.push((file, kind)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => missing += 1,
                Err(e) => return Err(e.into()),
            }
        }
        if inputs.len() == before {
            return Err("no known input".into());
        }
    }
    if let Some(review) = plan.review {
        if !plan
            .sources
            .iter()
            .any(|s| s.role == Role::Vault && Some(s.root.as_path()) == review.parent())
        {
            return Err("unbound journal".into());
        }
        inputs.push((review, Kind::Review))
    }
    let mut totals = Counts::default();
    for (i, (path, kind)) in inputs.iter().enumerate() {
        let origin = ((i + 1) as u128).to_le_bytes();
        let c = stage.import(&mut freeze, path, origin, *kind, || true)?;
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
    Ok(Report {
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
            if report.pending + report.failed + report.missing > 0 {
                30
            } else {
                0
            }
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
