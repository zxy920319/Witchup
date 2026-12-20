use super::*;
use rusqlite::params;

#[derive(serde::Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pid: u32,
    birth: String,
}
#[derive(Serialize)]
pub struct Outcome {
    pub pid: u32,
    pub status: &'static str,
}

impl Snapshot {
    fn find(&self, key: &Selection) -> Result<&Row> {
        if self.created.elapsed().as_secs() >= 60 || key.birth.is_empty() {
            return Err("refresh required".into());
        }
        self.rows
            .iter()
            .find(|r| r.pid == key.pid && r.birth == key.birth && r.path.is_some())
            .ok_or_else(|| "unknown selection".into())
    }
    pub fn known(
        &self,
        dir: &Path,
        key: &Selection,
        value: bool,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<bool> {
        let row = self.find(key)?;
        let path = row.path.as_deref().ok_or("unknown image")?;
        if !confirm(path) {
            return Ok(false);
        }
        self.find(key)?;
        let conn = db(dir)?;
        if value {
            conn.execute(
                "INSERT OR IGNORE INTO known_images(image) VALUES(?)",
                [marker(path)],
            )?;
        } else {
            conn.execute("DELETE FROM known_images WHERE image=?", [marker(path)])?;
        }
        Ok(true)
    }
    pub fn stop(
        &self,
        dir: &Path,
        keys: &[Selection],
        live: impl Fn() -> bool,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<Vec<Outcome>> {
        if !live() || keys.is_empty() || keys.len() > 10 {
            return Err("invalid selection".into());
        }
        let mut unique = BTreeSet::new();
        let mut rows = Vec::new();
        let mut names = Vec::new();
        for key in keys {
            let row = self.find(key)?;
            if !unique.insert(row.pid) || row.reason.is_some() {
                return Err("ineligible selection".into());
            }
            names.push(format!(
                "PID {} · {}",
                row.pid,
                row.path.as_deref().ok_or("unknown image")?
            ));
            rows.push(row);
        }
        if !live() || !confirm(&names.join("\n")) {
            return Ok(Vec::new());
        }
        let conn = db(dir)?;
        let mut result = Vec::new();
        for row in rows {
            let ready = || live() && self.created.elapsed().as_secs() < 60;
            let status = stop_one(&conn, row, ready).unwrap_or("unconfirmed");
            result.push(Outcome {
                pid: row.pid,
                status,
            });
        }
        Ok(result)
    }
}
fn stop_one(
    conn: &rusqlite::Connection,
    row: &Row,
    live: impl Fn() -> bool,
) -> Result<&'static str> {
    if !live() {
        return Ok("cancelled");
    }
    let Some(h) = handle(row.pid, true) else {
        return Ok("unavailable");
    };
    let verify = || -> Result<bool> {
        if unsafe { WaitForSingleObject(h.0, 0) } != WAIT_TIMEOUT
            || birth(h.0).map(|t| t.to_string()).as_ref() != Some(&row.birth)
        {
            return Ok(false);
        }
        let Some(current) = image(h.0) else {
            return Ok(false);
        };
        if row.path.as_ref() != Some(&current) {
            return Ok(false);
        }
        let map = parents()?;
        Ok(map.contains_key(&row.pid)
            && Guard::read(&map)?.reason(h.0, row.pid, &current).is_none())
    };
    if !verify()? {
        return Ok("changed");
    }
    let target: [u8; 32] = Sha256::new()
        .chain_update(b"stop-v1")
        .chain_update(row.pid.to_le_bytes())
        .chain_update(&row.birth)
        .chain_update(row.path.as_deref().ok_or("missing path")?)
        .finalize()
        .into();
    conn.execute(
        "INSERT INTO stop_log(target,status) VALUES(?,'pending')",
        [target],
    )?;
    let id = conn.last_insert_rowid();
    // The same retained process handle is used for both rechecks, the
    // individual stop and the exit wait. Never look up or stop descendants.
    let status = if !verify()? || !live() {
        "changed"
    } else if unsafe { TerminateProcess(h.0, 1) } == 0 {
        "unconfirmed"
    } else if unsafe { WaitForSingleObject(h.0, 3000) } == WAIT_OBJECT_0 {
        "exited"
    } else {
        "unconfirmed"
    };
    conn.execute(
        "UPDATE stop_log SET status=? WHERE id=? AND target=? AND status='pending'",
        params![status, id, target],
    )?;
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    #[test]
    #[ignore = "child only"]
    fn background_fixture() {
        if let Ok(expected) = std::env::var("WITCHUP_FIXTURE_REOPEN") {
            let dir = std::env::current_dir().unwrap();
            assert!(
                dir.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("witchup-process-test-")
            );
            let report = snapshot(&dir, || true).unwrap();
            let host = report
                .rows
                .iter()
                .find(|r| r.pid == std::process::id())
                .unwrap();
            assert_eq!(host.reason, Some("host"));
            assert_eq!(host.known, expected == "yes");
            return;
        }
        if std::env::var_os("WITCHUP_FIXTURE_PARENT").is_some() {
            // The test host owns the stdin writer. Its EOF releases the descendant
            // even if an assertion fails after the middle process has exited.
            let status = Command::new(std::env::current_exe().unwrap())
                .env_remove("WITCHUP_FIXTURE_PARENT")
                .creation_flags(0x08000000)
                .args([
                    "--ignored",
                    "--exact",
                    "processes::action::tests::background_fixture",
                ])
                .stdin(Stdio::inherit())
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let mut s = String::new();
        std::io::stdin().read_line(&mut s).unwrap();
    }
    #[test]
    #[ignore = "explicit local process snapshot and disposable child"]
    fn selected_child_only() -> Result<()> {
        let d = tempfile::Builder::new()
            .prefix("witchup-process-test-")
            .tempdir()?;
        let reopen = |expected: &str| -> Result<()> {
            let status = Command::new(std::env::current_exe()?)
                .current_dir(d.path())
                .env_clear()
                .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
                .env("WITCHUP_FIXTURE_REOPEN", expected)
                .creation_flags(0x08000000)
                .args([
                    "--ignored",
                    "--exact",
                    "processes::action::tests::background_fixture",
                ])
                .status()?;
            assert!(status.success());
            Ok(())
        };
        let path = d.path().join("Local Fixture.exe");
        std::fs::copy(std::env::current_exe()?, &path)?;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let mut child = Command::new(&path)
            .env_clear()
            .env("WITCHUP_FIXTURE_PARENT", "1")
            .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
            .args([
                "--ignored",
                "--exact",
                "processes::action::tests::background_fixture",
            ])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let pid = child.id();
        let dir = d.path();
        let deadline = Instant::now() + std::time::Duration::from_secs(8);
        let (mut snap, descendant) = loop {
            let view = snapshot(dir, || true)?;
            if let Some(row) = view
                .rows
                .iter()
                .find(|r| r.parent == Some(pid) && r.name == "Local Fixture.exe")
            {
                let key = Selection {
                    pid: row.pid,
                    birth: row.birth.clone(),
                };
                break (view, key);
            }
            assert!(Instant::now() < deadline, "test descendant did not start");
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let me = snap
            .rows
            .iter()
            .find(|r| r.pid == std::process::id())
            .unwrap();
        assert_eq!(me.reason, Some("host"));
        assert!(me.ports.contains(&port));
        let birth_of_host = me.birth.clone();
        let denied = Selection {
            pid: me.pid,
            birth: me.birth.clone(),
        };
        assert!(snap.known(dir, &denied, true, |_| true)?);
        reopen("yes")?;
        let fresh = snapshot(dir, || true)?;
        assert!(fresh.find(&denied)?.known);
        assert!(
            fresh
                .stop(
                    dir,
                    std::slice::from_ref(&denied),
                    || true,
                    |_| panic!("marked host")
                )
                .is_err()
        );
        assert!(fresh.known(dir, &denied, false, |_| true)?);
        reopen("no")?;
        assert!(
            snap.stop(dir, &[denied], || true, |_| panic!("host"))
                .is_err()
        );
        let index = snap.rows.iter().position(|r| r.pid == pid).unwrap();
        assert_eq!(snap.rows[index].parent, Some(std::process::id()));
        assert_eq!(snap.rows[index].reason, None);
        let key = Selection {
            pid,
            birth: snap.rows[index].birth.clone(),
        };
        let one = std::slice::from_ref(&key);
        assert!(
            snap.stop(
                dir,
                &vec![key.clone(); 11],
                || true,
                |_| panic!("over limit")
            )
            .is_err()
        );
        assert!(
            snap.stop(
                dir,
                &[key.clone(), key.clone()],
                || true,
                |_| panic!("duplicate")
            )
            .is_err()
        );
        assert!(snap.stop(dir, one, || true, |_| false)?.is_empty());
        assert!(snap.known(dir, &key, true, |_| true)?);
        let marked = snapshot(dir, || true)?;
        assert!(marked.find(&key)?.known);
        assert!(marked.known(dir, &key, false, |_| true)?);
        assert!(!snapshot(dir, || true)?.find(&key)?.known);
        snap.rows[index].birth = "1".to_string();
        let stale = Selection {
            pid,
            birth: "1".to_string(),
        };
        assert_eq!(
            snap.stop(dir, &[stale], || true, |_| true)?[0].status,
            "changed"
        );
        assert!(child.try_wait()?.is_none());
        let result = marked.stop(dir, one, || true, |text| text.contains("Local Fixture.exe"))?;
        assert_eq!(result[0].status, "exited");
        assert!(child.try_wait()?.is_some());
        let after = snapshot(dir, || true)?;
        assert!(after.find(&key).is_err());
        let orphan = after.find(&descendant)?;
        assert_eq!(orphan.parent, None);
        assert!(!orphan.known);
        assert!(orphan.ports.is_empty());
        assert!(
            after
                .find(&Selection {
                    pid: std::process::id(),
                    birth: birth_of_host
                })?
                .ports
                .contains(&port)
        );
        drop(child.stdin.take());
        let deadline = Instant::now() + std::time::Duration::from_secs(8);
        while snapshot(dir, || true)?.find(&descendant).is_ok() {
            assert!(Instant::now() < deadline, "stdin EOF did not release child");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            db(dir)?.query_row(
                "SELECT count(*) FROM stop_log WHERE status='exited'",
                [],
                |r| r.get::<_, usize>(0)
            )?,
            1
        );
        Ok(())
    }
}
