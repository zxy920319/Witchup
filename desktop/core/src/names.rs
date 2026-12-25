//! Compatibility names for the WuMode rename. New writes use the WuMode
//! identifiers. Reads accept the previous Witchup names until migration copies
//! or moves the old data. Identity values such as project slugs stay unchanged.
use crate::Result;
use std::{
    env,
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
};

pub const DB_NAME: &str = "wumode.db";
pub const LEGACY_DB_NAME: &str = "witchup.db";
pub const PROJECT_DIR: &str = ".wumode";
pub const LEGACY_PROJECT_DIR: &str = ".witchup";
pub const VAULT_HOLD: &str = ".wumode-vault-hold";
pub const LEGACY_VAULT_HOLD: &str = ".witchup-vault-hold";
pub const HELD_PREFIX: &str = ".wumode-held-";
pub const LEGACY_HELD_PREFIX: &str = ".witchup-held-";
pub const PARKED_SUFFIX: &str = ".wumode-parked";
pub const LEGACY_PARKED_SUFFIX: &str = ".witchup-parked";
pub const VAULT_DISABLED: &str = ".wumode-vault-disabled";
pub const LEGACY_VAULT_DISABLED: &str = ".witchup-vault-disabled";
pub const PREVIEW_ID: &str = "app.wumode.desktop.preview";
pub const LEGACY_PREVIEW_ID: &str = "app.witchup.desktop.preview";
pub const LOCALRC_ID: &str = "app.wumode.desktop.localrc";
pub const LEGACY_LOCALRC_ID: &str = "app.witchup.desktop.localrc";
pub const WORKTREE042_ID: &str = "app.wumode.desktop.worktree042";
pub const LEGACY_WORKTREE042_ID: &str = "app.witchup.desktop.worktree042";
pub const CLI_EXE: &str = "wumode.exe";
pub const LEGACY_CLI_EXE: &str = "witchup.exe";
pub const CLIENT_EXE: &str = "wumode-client.exe";
pub const LEGACY_CLIENT_EXE: &str = "witchup-client.exe";
pub const SKILL_DIR: &str = "wumode";
pub const LEGACY_SKILL_DIR: &str = "witchup";
pub const URI_SCHEME: &str = "wumode-core";
pub const LEGACY_URI_SCHEME: &str = "witchup-core";
pub const WORKER_VERSION_PREFIX: &str = "wumode-file-worker";
pub const LEGACY_WORKER_VERSION_PREFIX: &str = "witchup-file-worker";

pub fn env_var(new: &str, old: &str) -> std::result::Result<String, env::VarError> {
    env::var(new).or_else(|_| env::var(old))
}
pub fn env_var_os(new: &str, old: &str) -> Option<OsString> {
    env::var_os(new).or_else(|| env::var_os(old))
}
pub fn env_is_set(new: &str, old: &str) -> bool {
    env_var_os(new, old).is_some()
}

#[macro_export]
macro_rules! compat_option_env {
    ($new:literal, $old:literal) => {
        match option_env!($new) {
            Some(value) => Some(value),
            None => option_env!($old),
        }
    };
}

pub fn db_path(dir: &Path) -> PathBuf {
    dir.join(DB_NAME)
}
pub fn legacy_db_path(dir: &Path) -> PathBuf {
    dir.join(LEGACY_DB_NAME)
}

fn is_core_database_file(name: &str) -> bool {
    [DB_NAME, LEGACY_DB_NAME].iter().any(|database| {
        name == *database
            || ["-wal", "-shm", "-journal"]
                .iter()
                .any(|suffix| name == format!("{database}{suffix}"))
    })
}

fn sqlite_sidecar_base(name: &str) -> Option<&str> {
    ["-wal", "-shm", "-journal"].iter().find_map(|suffix| {
        let base = name.strip_suffix(suffix)?;
        (base.ends_with(".db") || base.ends_with(".sqlite") || base.ends_with(".sqlite3"))
            .then_some(base)
    })
}

// Take one coherent SQLite snapshot and publish it only after it is complete.
// Copying a main file and WAL sidecars separately can replay an old WAL onto a
// newer database on a later launch.
fn copy_db_family(
    from_dir: &Path,
    from_name: &str,
    to_dir: &Path,
    to_name: &str,
) -> crate::Result<()> {
    let source = from_dir.join(from_name);
    let target = to_dir.join(to_name);
    if target.try_exists()? || !source.try_exists()? {
        return Ok(());
    }
    fs::create_dir_all(to_dir)?;
    let temporary = to_dir.join(format!(".{to_name}.migrating"));
    let _ = fs::remove_file(&temporary);
    let source_db = rusqlite::Connection::open_with_flags(
        &source,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    let copied = (|| -> crate::Result<()> {
        let mut destination = rusqlite::Connection::open(&temporary)?;
        let backup = rusqlite::backup::Backup::new(&source_db, &mut destination)?;
        backup.run_to_completion(256, std::time::Duration::from_millis(10), None)?;
        Ok(())
    })();
    drop(source_db);
    if let Err(error) = copied {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    fs::rename(&temporary, &target)?;
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_tree(&entry.path(), &dest)?;
        } else if ty.is_file() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if is_core_database_file(&name) {
                continue;
            }
            // Once the new database exists, its WAL/SHM/journal is owned by
            // the new application. Never re-attach a retained legacy sidecar.
            if let Some(base) = sqlite_sidecar_base(&name) {
                if to.join(base).try_exists()? {
                    continue;
                }
            }
            if !dest.try_exists()? {
                fs::copy(entry.path(), dest)?;
            }
        }
    }
    Ok(())
}

/// Copy a previous Witchup app-data directory into the WuMode directory.
/// The old directory is left in place.
pub fn migrate_app_data(new_dir: &Path) -> Result<()> {
    let Some(name) = new_dir.file_name().and_then(OsStr::to_str) else {
        return Ok(());
    };
    let Some(parent) = new_dir.parent() else {
        return Ok(());
    };
    let legacy_name = match name {
        PREVIEW_ID => LEGACY_PREVIEW_ID,
        LOCALRC_ID => LEGACY_LOCALRC_ID,
        WORKTREE042_ID => LEGACY_WORKTREE042_ID,
        other if other.starts_with(PREVIEW_ID) => {
            // Smoke builds append a suffix to the preview identifier.
            return migrate_suffixed(parent, other, PREVIEW_ID, LEGACY_PREVIEW_ID, new_dir);
        }
        _ => return migrate_db(new_dir),
    };
    let old_dir = parent.join(legacy_name);
    if old_dir.is_dir() {
        copy_tree(&old_dir, new_dir)?;
        // The old directory stays as the recovery source. Backup directly from
        // it instead of reusing whatever copy_tree put in the new directory.
        copy_db_family(&old_dir, LEGACY_DB_NAME, new_dir, DB_NAME)?;
        copy_db_family(&old_dir, DB_NAME, new_dir, DB_NAME)?;
    }
    migrate_db(new_dir)
}

fn migrate_suffixed(
    parent: &Path,
    new_name: &str,
    new_prefix: &str,
    old_prefix: &str,
    new_dir: &Path,
) -> Result<()> {
    let suffix = &new_name[new_prefix.len()..];
    let old_dir = parent.join(format!("{old_prefix}{suffix}"));
    if old_dir.is_dir() {
        copy_tree(&old_dir, new_dir)?;
        copy_db_family(&old_dir, LEGACY_DB_NAME, new_dir, DB_NAME)?;
    }
    migrate_db(new_dir)
}

/// Copy witchup.db onto wumode.db when the new file is absent. The old
/// database stays until a later cleanup after a successful copy.
pub fn migrate_db(dir: &Path) -> Result<()> {
    if !dir.try_exists()? {
        return Ok(());
    }
    copy_db_family(dir, LEGACY_DB_NAME, dir, DB_NAME)?;
    Ok(())
}

pub fn project_dir_name(repo: &Path) -> &'static str {
    if repo.join(PROJECT_DIR).is_dir() {
        PROJECT_DIR
    } else if repo.join(LEGACY_PROJECT_DIR).is_dir() {
        LEGACY_PROJECT_DIR
    } else {
        PROJECT_DIR
    }
}

pub fn project_marker(repo: &Path) -> PathBuf {
    let current = repo.join(PROJECT_DIR).join("project.yaml");
    if current.is_file() {
        current
    } else {
        let legacy = repo.join(LEGACY_PROJECT_DIR).join("project.yaml");
        if legacy.is_file() {
            legacy
        } else {
            current
        }
    }
}

pub fn has_project_marker(repo: &Path) -> bool {
    repo.join(PROJECT_DIR).join("project.yaml").is_file()
        || repo.join(LEGACY_PROJECT_DIR).join("project.yaml").is_file()
}

pub fn worktrees_dir(repo: &Path) -> PathBuf {
    repo.join(PROJECT_DIR).join("worktrees")
}

pub fn legacy_worktrees_dir(repo: &Path) -> PathBuf {
    repo.join(LEGACY_PROJECT_DIR).join("worktrees")
}

pub fn is_worktrees_parent(repo: &Path, parent: &Path) -> bool {
    parent == worktrees_dir(repo) || parent == legacy_worktrees_dir(repo)
}

pub fn is_project_private(name: &str) -> bool {
    name == PROJECT_DIR || name == LEGACY_PROJECT_DIR
}

pub fn is_vault_hold(name: &str) -> bool {
    name == VAULT_HOLD || name == LEGACY_VAULT_HOLD
}

pub fn is_held_name(name: &str) -> bool {
    name.starts_with(HELD_PREFIX) || name.starts_with(LEGACY_HELD_PREFIX)
}

pub fn held_dir(tool: &str) -> String {
    format!("{HELD_PREFIX}{tool}")
}

pub fn vault_hold_path(root: &Path) -> PathBuf {
    let current = root.join(VAULT_HOLD);
    if current.is_dir() {
        current
    } else {
        let legacy = root.join(LEGACY_VAULT_HOLD);
        if legacy.is_dir() {
            legacy
        } else {
            current
        }
    }
}

pub fn vault_hold_for_token(parent: &Path, token: &str) -> PathBuf {
    let file = format!("{token}.hold");
    let current = parent.join(VAULT_HOLD);
    if current.join(&file).exists() {
        current
    } else {
        let legacy = parent.join(LEGACY_VAULT_HOLD);
        if legacy.join(&file).exists() {
            legacy
        } else {
            current
        }
    }
}

pub fn held_dir_for(root: &Path, tool: &str, restore: bool) -> String {
    let current = format!("{HELD_PREFIX}{tool}");
    if restore {
        if root.join(&current).is_dir() {
            current
        } else {
            let legacy = format!("{LEGACY_HELD_PREFIX}{tool}");
            if root.join(&legacy).is_dir() {
                legacy
            } else {
                current
            }
        }
    } else {
        current
    }
}

pub fn strip_parked_suffix(name: &str) -> &str {
    name.strip_suffix(PARKED_SUFFIX)
        .or_else(|| name.strip_suffix(LEGACY_PARKED_SUFFIX))
        .unwrap_or(name)
}

pub fn parked_sibling(path: &Path) -> PathBuf {
    existing_parked(path)
}

pub fn is_vault_disabled(name: &str) -> bool {
    name.ends_with(VAULT_DISABLED) || name.ends_with(LEGACY_VAULT_DISABLED)
}

pub fn strip_vault_disabled(name: &str) -> Option<&str> {
    name.strip_suffix(VAULT_DISABLED)
        .or_else(|| name.strip_suffix(LEGACY_VAULT_DISABLED))
}

pub fn is_parked(name: &str) -> bool {
    name.ends_with(PARKED_SUFFIX) || name.ends_with(LEGACY_PARKED_SUFFIX)
}

pub fn parked_path(path: &Path) -> PathBuf {
    let mut held = path.as_os_str().to_os_string();
    held.push(PARKED_SUFFIX);
    PathBuf::from(held)
}

pub fn existing_parked(path: &Path) -> PathBuf {
    let current = parked_path(path);
    if current.exists() {
        current
    } else {
        let mut held = path.as_os_str().to_os_string();
        held.push(LEGACY_PARKED_SUFFIX);
        let legacy = PathBuf::from(held);
        if legacy.exists() {
            legacy
        } else {
            current
        }
    }
}

pub fn cli_image(home: &Path) -> PathBuf {
    let bin = home.join(".local").join("bin");
    let current = bin.join(CLI_EXE);
    if current.is_file() {
        current
    } else {
        let legacy = bin.join(LEGACY_CLI_EXE);
        if legacy.is_file() {
            legacy
        } else {
            current
        }
    }
}

pub fn client_image(dir: &Path) -> PathBuf {
    let current = dir.join(CLIENT_EXE);
    if current.is_file() {
        current
    } else {
        let legacy = dir.join(LEGACY_CLIENT_EXE);
        if legacy.is_file() {
            legacy
        } else {
            current
        }
    }
}

pub fn skill_file(home: &Path) -> PathBuf {
    let current = home
        .join(".agents")
        .join("skills")
        .join(SKILL_DIR)
        .join("SKILL.md");
    if current.is_file() {
        current
    } else {
        let legacy = home
            .join(".agents")
            .join("skills")
            .join(LEGACY_SKILL_DIR)
            .join("SKILL.md");
        if legacy.is_file() {
            legacy
        } else {
            current
        }
    }
}

pub fn is_cli_exe(name: &str) -> bool {
    name.eq_ignore_ascii_case(CLI_EXE) || name.eq_ignore_ascii_case(LEGACY_CLI_EXE)
}

pub fn uri_registry_paths() -> [&'static str; 2] {
    [
        r"Software\Classes\wumode-core\shell\open\command",
        r"Software\Classes\witchup-core\shell\open\command",
    ]
}

pub fn worker_version_line(version: &str) -> String {
    format!("{WORKER_VERSION_PREFIX} {version} WF01")
}

pub fn worker_version_matches(line: &str, version: &str) -> bool {
    line == worker_version_line(version)
        || line == format!("{LEGACY_WORKER_VERSION_PREFIX} {version} WF01")
}

pub fn preview_dir(parent: &Path) -> PathBuf {
    let current = parent.join(PREVIEW_ID);
    if current.is_dir() {
        current
    } else {
        let legacy = parent.join(LEGACY_PREVIEW_ID);
        if legacy.is_dir() {
            legacy
        } else {
            current
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copies_legacy_database_without_removing_it() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = rusqlite::Connection::open(dir.path().join(LEGACY_DB_NAME)).unwrap();
        legacy
            .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(v TEXT); INSERT INTO t VALUES ('legacy');")
            .unwrap();
        migrate_db(dir.path()).unwrap();
        let current = rusqlite::Connection::open(dir.path().join(DB_NAME)).unwrap();
        current.execute("INSERT INTO t VALUES ('current')", []).unwrap();
        current.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        drop(current);
        migrate_db(dir.path()).unwrap();
        let count: i64 = rusqlite::Connection::open(dir.path().join(DB_NAME))
            .unwrap()
            .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2, "a repeated migration discarded new rows");
        assert!(dir.path().join(LEGACY_DB_NAME).is_file());
        drop(legacy);
    }
    #[test]
    fn copies_legacy_app_data_directory() {
        let base = tempfile::tempdir().unwrap();
        let old = base.path().join(LEGACY_PREVIEW_ID);
        fs::create_dir(&old).unwrap();
        rusqlite::Connection::open(old.join(LEGACY_DB_NAME))
            .unwrap()
            .execute_batch("CREATE TABLE t(v TEXT); INSERT INTO t VALUES ('auth');")
            .unwrap();
        fs::write(old.join("inventory.db"), b"scan").unwrap();
        let new = base.path().join(PREVIEW_ID);
        migrate_app_data(&new).unwrap();
        let value: String = rusqlite::Connection::open(new.join(DB_NAME))
            .unwrap()
            .query_row("SELECT v FROM t", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "auth");
        assert_eq!(fs::read(new.join("inventory.db")).unwrap(), b"scan");
        assert!(old.join(LEGACY_DB_NAME).is_file());
    }
    #[test]
    fn does_not_reattach_an_old_sidecar_to_a_current_database() {
        let base = tempfile::tempdir().unwrap();
        let old = base.path().join("old");
        let new = base.path().join("new");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("inventory.db"), b"old").unwrap();
        fs::write(old.join("inventory.db-wal"), b"stale").unwrap();
        fs::write(new.join("inventory.db"), b"current").unwrap();
        copy_tree(&old, &new).unwrap();
        assert!(!new.join("inventory.db-wal").exists());
        assert_eq!(fs::read(new.join("inventory.db")).unwrap(), b"current");
    }
}
