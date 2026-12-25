//! Read-only comparison. A caller-supplied digest is not a release grant.
mod recovery;
use crate::{Result, scan, tools::package::verify_signature, unique};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
};

const NAMES: [&str; 3] = ["WuMode.exe", "WuMode-File-Worker.exe", "WuMode-MFT.exe"];
const SOURCE: &str = "https://github.com/zxy920319/WuMode-Deck";
const LEGACY_SOURCE: &str = "https://github.com/zxy920319/Witchup";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    current: Selection,
    target: Selection,
    #[serde(default)]
    pending: Option<Pending>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    scans: u32,
    transfers: u32,
    holds: u32,
    delegations: u32,
    approvals: u32,
    receipts: u32,
    unknown: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    directory: PathBuf,
    manifest_sha256: String,
}
#[derive(Deserialize)]
struct Inventory {
    schema: u32,
    source: String,
    source_commit: String,
    version: String,
    rehearsal: bool,
    #[serde(default)]
    internal_signed: bool,
    components: Vec<Component>,
    client: String,
    migration: String,
}
#[derive(Deserialize)]
struct Component {
    path: String,
    architecture: String,
    version: String,
    source_commit: String,
    sha256: String,
    signer: String,
    protocol_min: String,
    protocol_max: String,
}
struct Snapshot {
    // Keep parent and file handles open during the entire comparison.
    _pins: Vec<File>,
    inventory: Inventory,
    version: [u16; 3],
    hashes: [String; 3],
    signer: String,
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn version(text: &str) -> Result<[u16; 3]> {
    let mut parts = text.split('.');
    let mut value = [0; 3];
    for item in &mut value {
        let part = parts.next().ok_or("short version")?;
        *item = part.parse()?;
        if item.to_string() != part {
            return Err("noncanonical version".into());
        }
    }
    if parts.next().is_some() || value[0] > 255 || value[1] > 255 {
        return Err("invalid MSI version".into());
    }
    Ok(value)
}
fn binary(file: &mut File) -> Result<String> {
    if !(128..=512 * 1024 * 1024).contains(&file.metadata()?.len()) {
        return Err("invalid size".into());
    }
    let mut header = [0; 64];
    file.read_exact(&mut header)?;
    let offset = u32::from_le_bytes(header[60..].try_into()?);
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut machine = [0; 6];
    file.read_exact(&mut machine)?;
    if &header[..2] != b"MZ" || machine != [80, 69, 0, 0, 100, 134] {
        return Err("wrong architecture".into());
    }
    file.rewind()?;
    let mut digest = Sha256::new();
    std::io::copy(file, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}
fn inspect(selection: Selection) -> Result<Snapshot> {
    inspect_directory(selection.directory, Some(&selection.manifest_sha256))
}
fn inspect_directory(root: PathBuf, expected: Option<&str>) -> Result<Snapshot> {
    if root
        .iter()
        .any(|part| scan::private(&part.to_string_lossy()))
    {
        return Err("private directory".into());
    }
    let mut pins = scan::local_directory(&root)?;
    let manifest = scan::open(&root.join("components.json"), false)?;
    let mut data = Vec::new();
    (&manifest).take(65537).read_to_end(&mut data)?;
    if data.len() > 65536
        || expected
            .is_some_and(|pin| !format!("{:x}", Sha256::digest(&data)).eq_ignore_ascii_case(pin))
    {
        return Err("unverified inventory".into());
    }
    pins.push(manifest);
    unique::check(&data)?;
    let m: Inventory = serde_json::from_slice(&data)?;
    if m.schema != 1
        || (m.source != SOURCE && m.source != LEGACY_SOURCE)
        || !hex(&m.source_commit, 40)
        || !matches!(m.components.len(), 2 | 3)
        || m.rehearsal != m.internal_signed
        || m.client != "independent"
        || m.migration != "no automatic cutover"
    {
        return Err("unknown inventory".into());
    }
    let version = version(&m.version)?;
    let signer = m.components[0].signer.to_ascii_lowercase();
    let mut hashes: [String; 3] = Default::default();
    for (index, name) in NAMES.iter().take(m.components.len()).enumerate() {
        let protocol = if index == 2 { "MFT1" } else { "WF01" };
        let c = m
            .components
            .iter()
            .find(|c| c.path == *name)
            .ok_or("missing component")?;
        if c.architecture != "x86_64"
            || c.version != m.version
            || c.source_commit != m.source_commit
            || c.protocol_min != protocol
            || c.protocol_max != protocol
            || !hex(&signer, 40)
            || !c.signer.eq_ignore_ascii_case(&signer)
        {
            return Err("incompatible component".into());
        }
        let path = root.join(name);
        let mut file = scan::open(&path, false)?;
        hashes[index] = binary(&mut file)?;
        if !hashes[index].eq_ignore_ascii_case(&c.sha256) {
            return Err("hash mismatch".into());
        }
        verify_signature(&path, &file, Some(&signer))?;
        pins.push(file);
    }
    Ok(Snapshot {
        _pins: pins,
        inventory: m,
        version,
        hashes,
        signer,
    })
}
fn compare(current: &Snapshot, target: &Snapshot, pending: Option<Pending>) -> Value {
    let changed: Vec<_> = NAMES
        .iter()
        .enumerate()
        .filter_map(|(i, name)| (current.hashes[i] != target.hashes[i]).then_some(*name))
        .collect();
    let decision = if current.signer != target.signer
        || current.inventory.internal_signed != target.inventory.internal_signed
    {
        "review_source"
    } else if target.version < current.version {
        "rollback_review"
    } else if current.version == target.version
        && changed.is_empty()
        && current.inventory.source_commit == target.inventory.source_commit
    {
        "no_update"
    } else if current.version == target.version || changed.is_empty() {
        "conflicting_version"
    } else if !changed.contains(&NAMES[0]) {
        "worker_requires_matching_host"
    } else if pending.is_none_or(|p| {
        p.unknown
            || [
                p.scans,
                p.transfers,
                p.holds,
                p.delegations,
                p.approvals,
                p.receipts,
            ]
            .iter()
            .any(|&n| n > 0)
    }) {
        "defer"
    } else {
        "staged_self_check_required"
    };
    json!({"decision":decision,"source":SOURCE,"current":current.inventory.version,"target":target.inventory.version,
        "current_commit":current.inventory.source_commit,"target_commit":target.inventory.source_commit,
        "internal":target.inventory.internal_signed,"changed":changed,"activation":false,"download":false,"replay":false})
}
#[derive(Default, Debug, serde::Serialize, PartialEq)]
pub struct Activity {
    pub scans: bool,
    pub transfers: bool,
    pub holds: bool,
    pub delegations: bool,
    pub approvals: bool,
    pub receipts: bool,
    pub unknown: bool,
}

/// Read a single consistent snapshot without creating tables, advancing tasks
/// or acknowledging outbox entries. Missing optional features have no rows.
pub fn activity(dir: &std::path::Path) -> Activity {
    fn read(path: &std::path::Path) -> Result<Activity> {
        use rusqlite::{Connection, OpenFlags};
        let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_millis(200))?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON")?;
        let tx = db.transaction()?;
        let exists = |name: &str| {
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=? AND type='table')",
                [name],
                |r| r.get::<_, bool>(0),
            )
        };
        let any = |sql: &str| tx.query_row(sql, [], |r| r.get::<_, bool>(0));
        let mut state = Activity {
            scans: any("SELECT EXISTS(SELECT 1 FROM scans WHERE status IN ('pending','running'))")?,
            ..Activity::default()
        };
        if exists("local_holds")? {
            state.holds = any(
                "SELECT EXISTS(SELECT 1 FROM local_holds WHERE phase NOT IN ('held','restored'))",
            )?;
        }
        let turns = exists("turns")?;
        let events = exists("turn_events")?;
        state.unknown = turns != events;
        if turns {
            state.approvals = any(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE phase IN ('intent','proposed','review'))",
            )?;
            state.delegations = any(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE phase NOT IN ('complete','cancelled','intent','proposed','review','unknown'))",
            )?;
            state.unknown |= any("SELECT EXISTS(SELECT 1 FROM turns WHERE phase='unknown')")?;
        }
        if events {
            state.receipts = any("SELECT EXISTS(SELECT 1 FROM turn_events WHERE ack=0)")?;
        }
        Ok(state)
    }
    let db = crate::names::db_path(dir);
    let db = if db.exists() {
        db
    } else {
        crate::names::legacy_db_path(dir)
    };
    read(&db).unwrap_or(Activity {
        unknown: true,
        ..Activity::default()
    })
}

#[derive(serde::Serialize)]
pub struct Preview {
    #[serde(flatten)]
    report: Value,
    pub activity: Activity,
}
/// Native picker only. The target inventory has no independent release pin.
/// A local comparison must not make any claim about release eligibility.
pub fn preview(
    target: PathBuf,
    running: &str,
    worker: [u8; 32],
    data: &std::path::Path,
) -> Result<Preview> {
    let exe = std::env::current_exe()?;
    if exe.file_name().and_then(|v| v.to_str()) != Some(NAMES[0]) {
        return Err("unexpected host".into());
    }
    let current = inspect_directory(exe.parent().ok_or("missing directory")?.to_owned(), None)?;
    if current.inventory.version != running
        || !worker
            .iter()
            .zip(current.hashes[1].as_bytes().as_chunks::<2>().0)
            .all(|(byte, hex)| {
                std::str::from_utf8(hex)
                    .ok()
                    .and_then(|s| u8::from_str_radix(s, 16).ok())
                    == Some(*byte)
            })
    {
        return Err("installed version mismatch".into());
    }
    let mut report = compare(&current, &inspect_directory(target, None)?, None);
    report["source_verified"] = json!(false);
    Ok(Preview {
        report,
        activity: activity(data),
    })
}
fn check(reader: impl Read) -> Result<Value> {
    let mut data = Vec::new();
    reader.take(16385).read_to_end(&mut data)?;
    if data.len() > 16384 {
        return Err("oversize".into());
    }
    unique::check(&data)?;
    if serde_json::from_slice::<Value>(&data)?
        .get("operation")
        .is_some()
    {
        return serde_json::from_slice::<recovery::Request>(&data)?.evaluate();
    }
    let input: Input = serde_json::from_slice(&data)?;
    Ok(compare(
        &inspect(input.current)?,
        &inspect(input.target)?,
        input.pending,
    ))
}
pub fn run() -> i32 {
    let (result, code) = match check(std::io::stdin().lock()) {
        Ok(report) => (report, 0),
        Err(_) => (
            json!({"decision":"verification_failed","activation":false,"download":false,"replay":false,"restore":false,"restore_grants":false}),
            50,
        ),
    };
    if writeln!(std::io::stdout().lock(), "{result}").is_err() {
        return 50;
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspecting_pending_work_neither_recovers_nor_acknowledges() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        assert!(activity(dir).unknown);
        assert!(!dir.join("wumode.db").exists());
        let db = crate::store::control(dir)?;
        assert_eq!(activity(dir), Activity::default());
        db.execute_batch("CREATE TABLE turns(phase TEXT); CREATE TABLE turn_events(ack INTEGER);
            CREATE TABLE local_holds(phase TEXT); INSERT INTO turns VALUES('unknown'),('proposed'),('started');
            INSERT INTO turn_events VALUES(0); INSERT INTO local_holds VALUES('returning');
            INSERT INTO scans(status) VALUES('pending')")?;
        let snapshot = activity(dir);
        assert!(
            snapshot.unknown
                && snapshot.receipts
                && snapshot.approvals
                && snapshot.delegations
                && snapshot.holds
                && snapshot.scans
        );
        assert_eq!(snapshot, activity(dir));
        db.execute_batch(
            "UPDATE turns SET phase='complete'; UPDATE turn_events SET ack=1;
            UPDATE local_holds SET phase='held'; UPDATE scans SET status='complete'",
        )?;
        assert_eq!(activity(dir), Activity::default());
        db.execute_batch("DROP TABLE turns")?;
        assert!(activity(dir).unknown);
        Ok(())
    }
    fn sample(v: &str) -> Snapshot {
        Snapshot {
            inventory: Inventory {
                schema: 1,
                source: SOURCE.into(),
                source_commit: "a".repeat(40),
                version: v.into(),
                rehearsal: false,
                internal_signed: false,
                components: vec![],
                client: "independent".into(),
                migration: "no automatic cutover".into(),
            },
            version: version(v).unwrap(),
            _pins: vec![],
            hashes: ["a".repeat(64), "b".repeat(64), String::new()],
            signer: "1".repeat(40),
        }
    }
    #[test]
    fn compare_before_stopping_or_switching() {
        let current = sample("0.1.9");
        let mut next = sample("0.1.10");
        let decide = |next: &Snapshot| {
            let report = compare(
                &current,
                next,
                Some(Pending {
                    scans: 0,
                    transfers: 0,
                    holds: 0,
                    delegations: 0,
                    approvals: 0,
                    receipts: 0,
                    unknown: false,
                }),
            );
            assert_eq!(report["activation"], false);
            report["decision"].clone()
        };
        assert_eq!(decide(&current), "no_update");
        assert_eq!(decide(&next), "conflicting_version");
        next.hashes[1] = "c".repeat(64);
        assert_eq!(decide(&next), "worker_requires_matching_host");
        next.hashes[1] = current.hashes[1].clone();
        next.hashes[0] = "d".repeat(64);
        assert_eq!(decide(&next), "staged_self_check_required");
        assert_eq!(compare(&current, &next, None)["decision"], "defer");
        next.signer = "0".repeat(40);
        assert_eq!(decide(&next), "review_source");
    }
    #[test]
    fn reject_ambiguous_or_out_of_range_versions() {
        for v in [
            "1.0",
            "1.02.3",
            "1.0.0-beta",
            "256.0.1",
            "1.1.65536",
            "1.2.3.4",
        ] {
            assert!(version(v).is_err());
        }
        assert_eq!(version("255.255.65535").unwrap(), [255, 255, 65535]);
        assert!(check(&b"{\"target\":1,\"target\":2}"[..]).is_err());
        assert!(check(&[0; 16385][..]).is_err());
    }
}
