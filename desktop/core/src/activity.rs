//! Observe exactly one file the user selected. Never enumerate sessions,
//! inspect command lines or treat a file handle as proof of inference.
use super::*;
use rusqlite::OptionalExtension;
use std::ptr::null;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::RestartManager::*;

struct Session(u32);
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            RmEndSession(self.0);
        }
    }
}
fn occupied(path: &Path) -> Result<bool> {
    let mut id = 0;
    let mut key = [0u16; 33];
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        if RmStartSession(&mut id, 0, key.as_mut_ptr()) != 0 {
            return Err("unavailable".into());
        }
        let _session = Session(id);
        if RmRegisterResources(id, 1, &name.as_ptr(), 0, null(), 0, null()) != 0 {
            return Err("not supported".into());
        }
        let mut list = vec![RM_PROCESS_INFO::default(); 128];
        let (mut needed, mut count, mut reasons) = (0, list.len() as u32, 0);
        let status = RmGetList(id, &mut needed, &mut count, list.as_mut_ptr(), &mut reasons);
        if status != 0 || count as usize > list.len() // The pinned identity handle makes this process a reported user.
            || reasons & !(RmRebootReasonDetectedSelf as u32) != 0
        {
            return Err("unknown".into());
        }
        Ok(list[..count as usize]
            .iter()
            .any(|p| p.Process.dwProcessId != std::process::id()))
    }
}
#[derive(Default, Serialize, serde::Deserialize)]
pub struct History {
    pub first: Option<i64>,
    pub last: Option<i64>,
    pub starts: u64,
    pub gaps: u64,
    pub recent: Vec<(i64, Option<bool>)>,
}
impl History {
    fn record(&mut self, at: i64, value: Option<bool>, restart: bool) {
        let previous = self.recent.last().copied();
        let gap = previous.is_some_and(|(t, _)| restart || at < t || at.saturating_sub(t) > 8);
        // A failed sample immediately after a restart is one blind interval.
        // Consecutive unknown samples do not imply repeated disconnects.
        let already_unknown = matches!(previous, Some((_, None)));
        if gap {
            self.recent.clear()
        }
        if (gap || value.is_none()) && !already_unknown {
            self.gaps += 1
        }
        if value == Some(true) {
            if self.first.is_none() || (!gap && matches!(previous, Some((_, Some(false))))) {
                self.starts += 1
            }
            self.first.get_or_insert(at);
            self.last = Some(at);
        }
        self.recent.push((at, value));
        if self.recent.len() > 12 {
            self.recent.remove(0);
        }
    }
}
pub struct Watch {
    grant: Grant,
    run: i64,
    name: String,
    stamp: [u8; 32],
    since: Instant,
    previous: Option<Instant>,
}
fn target(dir: &Path, run: i64, entry: i64) -> Result<(String, [u8; 32])> {
    crate::store::published(dir, run, |tx| {
        Ok(tx.query_row("SELECT e.path,l.stamp FROM entries e JOIN locations l ON l.entry=e.rowid AND e.run=l.run WHERE e.run=? AND e.rowid=? AND e.category='model'",params![run,entry],|r|Ok((r.get(0)?,r.get(1)?)))?)
    })
}
fn connection(dir: &Path) -> Result<Connection> {
    let c = control(dir)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS model_activity(stamp BLOB PRIMARY KEY,history BLOB NOT NULL)",
    )?;
    Ok(c)
}
fn load(c: &Connection, stamp: [u8; 32]) -> Result<History> {
    let row = c
        .query_row(
            "SELECT history FROM model_activity WHERE stamp=?",
            [stamp],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?;
    if let Some(data) = row {
        Ok(serde_json::from_slice(&data)?)
    } else {
        Ok(History::default())
    }
}
pub fn history(dir: &Path, run: i64, entry: i64) -> Result<History> {
    load(&connection(dir)?, target(dir, run, entry)?.1)
}
impl Watch {
    pub fn start(
        dir: &Path,
        root: &Path,
        run: i64,
        entry: i64,
        confirm: impl FnOnce(&Path) -> bool,
    ) -> Result<Option<Self>> {
        let grant = Grant::local(root, &[dir.to_owned()], false)?;
        if scope(dir, run)? != grant.scope()? {
            return Err("wrong root".into());
        }
        let (name, stamp) = target(dir, run, entry)?;
        let path = relative_path(&grant, &name)?;
        if !confirm(&path) {
            return Ok(None);
        }
        Ok(Some(Self {
            grant,
            run,
            name,
            stamp,
            since: Instant::now(),
            previous: None,
        }))
    }
    pub fn sample(&mut self, dir: &Path, live: impl Fn() -> bool) -> Result<History> {
        let valid = || live() && self.since.elapsed() < Duration::from_secs(60);
        if !valid()
            || self
                .previous
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return Err("not active".into());
        }
        crate::store::published(dir, self.run, |_| Ok(()))?;
        let result = (|| -> Result<bool> {
            self.grant.check_root()?;
            let path = relative_path(&self.grant, &self.name)?;
            let _pins = local_directory(path.parent().ok_or("no parent")?)?;
            let f = open(&path, false)?;
            if location_stamp(&f, &self.name)? != self.stamp || links(&f)? != 1 {
                return Err("changed".into());
            }
            occupied(&path)
        })()
        .ok();
        if !valid() {
            return Err("revoked".into());
        }
        let mut db = connection(dir)?;
        let tx = db.transaction()?;
        let mut data = load(&tx, self.stamp)?;
        let at = tx.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
        data.record(at, result, self.previous.is_none());
        tx.execute(
            "INSERT OR REPLACE INTO model_activity VALUES(?,?)",
            params![self.stamp, serde_json::to_vec(&data)?],
        )?;
        if !valid() {
            return Err("revoked".into());
        }
        tx.commit()?;
        self.previous = Some(Instant::now());
        Ok(data)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gaps_not_inference() {
        let mut h = History::default();
        for (at, value) in [(1, true), (2, true), (3, false), (4, true), (8, true)] {
            h.record(at, Some(value), false)
        }
        assert_eq!(
            (h.first, h.last, h.starts, h.gaps),
            (Some(1), Some(8), 2, 0)
        );
        h.record(9, None, false);
        assert_eq!(
            (h.first, h.last, h.starts, h.gaps),
            (Some(1), Some(8), 2, 1)
        );
        h.record(10, Some(true), false);
        h.record(24, Some(true), false);
        h.record(25, Some(true), true);
        assert_eq!((h.last, h.starts, h.gaps), (Some(25), 2, 3));
    }
    #[test]
    fn uninterrupted_unknown_period_counts_once() {
        let mut h = History::default();
        h.record(1, Some(true), false);
        h.record(11, None, true);
        h.record(13, None, false);
        h.record(26, Some(true), true);
        assert_eq!(
            (h.first, h.last, h.starts, h.gaps),
            (Some(1), Some(26), 1, 1)
        );
        h.record(28, Some(false), false);
        h.record(30, Some(true), false);
        assert_eq!((h.starts, h.gaps), (2, 1));
    }
    #[test]
    #[ignore = "explicit generated file and Windows resource observation"]
    fn observe_selected_file() -> Result<()> {
        let state = tempfile::tempdir()?;
        let files = tempfile::tempdir()?;
        let root = files.path();
        let dir = state.path();
        let path = root.join("sample.gguf");
        fs::write(&path, b"weight")?;
        let g = Grant::local(root, &[dir.to_owned()], false)?;
        let run = crate::scan(dir, &super::super::recovery_tests::worker()?, &g, |_| {})?.id;
        let entry = crate::model_page(dir, run, "", 0)?[0].entry;
        let mut watch = Watch::start(dir, root, run, entry, |_| true)?.unwrap();
        assert!(watch.sample(dir, || false).is_err());
        assert_eq!(watch.sample(dir, || true)?.recent[0].1, Some(false));
        assert!(watch.sample(dir, || true).is_err());
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "scan::cleanup::activity::tests::open_fixture",
                "--ignored",
                "--nocapture",
            ])
            .current_dir(root)
            .env_clear()
            .env("SystemRoot", std::env::var("SystemRoot")?)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        use std::io::BufRead;
        let mut output = std::io::BufReader::new(child.stdout.take().unwrap());
        let ready = (&mut output)
            .lines()
            .map_while(|x| x.ok())
            .any(|s| s.contains("READY"));
        assert!(ready);
        std::thread::sleep(Duration::from_secs(2));
        let result = watch.sample(dir, || true)?;
        drop(child.stdin.take());
        assert!(child.wait()?.success());
        assert_eq!(result.recent[1].1, Some(true));
        std::thread::sleep(Duration::from_secs(2));
        let result = watch.sample(dir, || true)?;
        assert_eq!(result.recent[2].1, Some(false));
        assert_eq!(history(dir, run, entry)?.starts, 1);
        Ok(())
    }
    #[test]
    #[ignore = "child of observe_selected_file"]
    fn open_fixture() {
        use std::io::Read;
        let _f = File::open("sample.gguf").unwrap();
        println!("READY");
        let _ = std::io::stdin().read(&mut [0u8]);
    }
}
