//! Cold database evidence only. No repair, SQL writes, task admission or grant restoration.
use super::{hex, version};
use crate::{Result, scan};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Request {
    Quiescence {
        directory: PathBuf,
    },
    Checkpoint {
        directory: PathBuf,
    },
    Reconcile {
        directory: PathBuf,
        checkpoint: String,
        installed: String,
        registered: Option<String>,
        running: Option<String>,
        launch: Launch,
        outcome_unknown: bool,
        receipts_pending: bool,
    },
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Launch {
    Verified,
    Failed,
    Unknown,
}

fn fingerprint(root: &Path) -> Result<String> {
    if root
        .iter()
        .any(|part| scan::private(&part.to_string_lossy()))
    {
        return Err("private directory".into());
    }
    let mut pins = scan::local_directory(root)?;
    let mut hash = Sha256::new();
    hash.update(b"witchup-cold-databases-v1");
    hash.update(serde_json::to_vec(root)?);
    let mut absent = Vec::new();
    let control = if root.join(crate::names::DB_NAME).exists() {
        crate::names::DB_NAME
    } else {
        crate::names::LEGACY_DB_NAME
    };
    for db in [control, "inventory.db"] {
        let mut present = false;
        for suffix in ["", "-wal", "-journal"] {
            let name = format!("{db}{suffix}");
            let path = root.join(&name);
            hash.update(name.as_bytes());
            let mut file = match scan::open(&path, false) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && name != control => {
                    absent.push(path);
                    hash.update([0]);
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if scan::links(&file)? != 1 {
                return Err("unexpected alias".into());
            }
            if suffix.is_empty() {
                let mut magic = [0; 16];
                file.read_exact(&mut magic)?;
                if &magic != b"SQLite format 3\0" {
                    return Err("not SQLite".into());
                }
                file.rewind()?;
                present = true;
            } else if !present {
                return Err("orphaned journal".into());
            }
            let len = file.metadata()?.len();
            hash.update([1]);
            hash.update(len.to_be_bytes());
            if std::io::copy(&mut file, &mut hash)? != len {
                return Err("unstable data".into());
            }
            pins.push(file);
        }
    }
    for path in absent {
        if !matches!(std::fs::symlink_metadata(path),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Err("data appeared".into());
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

impl Request {
    pub(super) fn evaluate(self) -> Result<Value> {
        let mut report = json!({"activation":false,"download":false,"restore":false,"replay":false,"restore_grants":false});
        match self {
            Self::Quiescence { directory } => {
                // Require a cold database both before and after the read transaction.
                // Only the external updater owns the exclusive startup gate.
                let before = fingerprint(&directory)?;
                let state = super::activity(&directory);
                let after = fingerprint(&directory)?;
                let clear = before == after && state == super::Activity::default();
                report["decision"] = json!(if clear { "idle" } else { "defer" });
                report["checkpoint"] = json!(after);
                report["activity"] = serde_json::to_value(state)?;
            }
            Self::Checkpoint { directory } => {
                report["checkpoint"] = json!(fingerprint(&directory)?);
                report["decision"] = json!("checkpoint_recorded");
            }
            Self::Reconcile {
                directory,
                checkpoint,
                installed,
                registered,
                running,
                launch,
                outcome_unknown,
                receipts_pending,
            } => {
                if !hex(&checkpoint, 64) {
                    return Err("invalid baseline".into());
                }
                version(&installed)?;
                let mut actions = vec![];
                if !fingerprint(&directory)?.eq_ignore_ascii_case(&checkpoint) {
                    actions.push("preserve_changed_databases");
                }
                if registered.as_ref() != Some(&installed) {
                    actions.push("reconcile_installer_registration")
                }
                if outcome_unknown {
                    actions.push("reconcile_file_and_task_effects")
                }
                if receipts_pending {
                    actions.push("retain_pending_receipts")
                }
                match launch {
                    Launch::Unknown => actions.push("locate_existing_process"),
                    Launch::Failed => actions.push("review_compatible_repair"),
                    Launch::Verified if running.as_ref() != Some(&installed) => {
                        actions.push("verify_running_version")
                    }
                    Launch::Verified => {}
                }
                report["decision"] = json!(if actions.is_empty() {
                    "versions_match"
                } else {
                    "manual_reconciliation"
                });
                report["actions"] = json!(actions);
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retain_writes_after_upgrade_and_never_replay_unconfirmed_work() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let db = crate::store::control(root)?;
        db.execute_batch("CREATE TABLE edits(body TEXT);INSERT INTO edits VALUES('before')")?;
        assert!(fingerprint(root).is_err());
        drop(db);
        let checkpoint = fingerprint(root)?;
        let db = crate::store::control(root)?;
        db.execute_batch("UPDATE edits SET body='after!';PRAGMA user_version=2")?;
        drop(db);
        let request = || Request::Reconcile {
            directory: root.into(),
            checkpoint: checkpoint.clone(),
            installed: "0.1.0".into(),
            registered: Some("0.1.1".into()),
            running: None,
            launch: Launch::Unknown,
            outcome_unknown: true,
            receipts_pending: true,
        };
        let result = request().evaluate()?;
        assert_eq!(result, request().evaluate()?);
        assert_eq!(
            result["actions"],
            json!([
                "preserve_changed_databases",
                "reconcile_installer_registration",
                "reconcile_file_and_task_effects",
                "retain_pending_receipts",
                "locate_existing_process"
            ])
        );
        for key in ["restore", "activation", "restore_grants", "replay"] {
            assert_eq!(result[key], false)
        }
        let db = crate::store::control(root)?;
        assert_eq!(
            db.query_row("SELECT body FROM edits", [], |row| row.get::<_, String>(0))?,
            "after!"
        );
        Ok(())
    }
}
