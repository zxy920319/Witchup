#![cfg(windows)]
use std::{
    fs::File,
    io::Write,
    mem::size_of,
    os::windows::io::AsRawHandle,
    process::{Child, Command, Stdio},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{Foundation::*, System::JobObjects::*, UI::WindowsAndMessaging::*},
    core::w,
};
const EXE: &str = env!("CARGO_BIN_EXE_fixture");
struct Job(HANDLE);
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
impl Job {
    fn new() -> Self {
        unsafe {
            let job = Self(CreateJobObjectW(null_mut(), std::ptr::null()));
            assert!(!job.0.is_null());
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            assert_ne!(
                SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32
                ),
                0
            );
            job
        }
    }
    fn count(&self) -> u32 {
        unsafe {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            assert_ne!(
                QueryInformationJobObject(
                    self.0,
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    null_mut()
                ),
                0
            );
            info.ActiveProcesses
        }
    }
    fn await_count(&self, n: u32) {
        let start = Instant::now();
        while self.count() != n {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5))
        }
    }
    fn launch(&self, paused: bool) -> Option<Child> {
        if paused {
            return None;
        }
        // Cooperative fixture cannot spawn its child until the job owns it.
        let mut p = Command::new(EXE)
            .arg("parent")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        assert_ne!(
            unsafe { AssignProcessToJobObject(self.0, p.as_raw_handle()) },
            0
        );
        p.stdin.take().unwrap().write_all(&[1]).unwrap();
        self.await_count(2);
        Some(p)
    }
}
fn window() -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("probe"),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!hwnd.is_null());
        hwnd
    }
}
#[derive(Default)]
struct Host {
    events: Vec<&'static str>,
    paused: bool,
}
impl Host {
    fn publish(&mut self, event: &'static str) {
        if event == "paused" {
            self.paused = true
        }
        self.events.push(event)
    }
    fn resume(&self, cursor: usize) -> impl Iterator<Item = (usize, &&'static str)> {
        self.events.iter().enumerate().skip(cursor)
    }
}
#[test]
fn av10_window_and_offline_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("instance");
    let owner = File::create(&lock).unwrap();
    owner.try_lock().unwrap();
    assert!(File::open(&lock).unwrap().try_lock().is_err());
    let mut host = Host::default();
    host.publish("ready");
    let first = window();
    let mut view = host.events.clone();
    assert_ne!(unsafe { DestroyWindow(first) }, 0);
    let job = Job::new();
    let mut managed = job.launch(host.paused).unwrap();
    host.publish("started");
    host.publish("paused");
    let second = window();
    for _ in 0..2 {
        for (sequence, event) in host.resume(view.len()) {
            assert_eq!(sequence, view.len());
            view.push(*event);
        }
    }
    assert_eq!(view, ["ready", "started", "paused"]);
    assert!(job.launch(host.paused).is_none());
    assert_eq!(job.count(), 2);
    let now = Instant::now();
    assert_ne!(unsafe { TerminateJobObject(job.0, 1) }, 0);
    job.await_count(0);
    assert!(!managed.wait().unwrap().success());
    println!("job cancel (including descendant) {:?}", now.elapsed());
    assert_ne!(unsafe { DestroyWindow(second) }, 0);
}
#[test]
fn av06_external_pair_survives_exit() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    let mut pair = [0, 1].map(|_| {
        Command::new(EXE)
            .arg("leaf")
            .current_dir(dir.path())
            .env("FIXTURE_TICKET", "one")
            .spawn()
            .unwrap()
    });
    let gate = desktop_probe::Gate::default();
    let p = gate.authorize();
    let cleanup_preview = |finished: bool, scope: Option<&std::path::Path>| {
        gate.accepts(p) && finished && scope == Some(dir.path())
    };
    assert!(!cleanup_preview(false, Some(dir.path())));
    assert!(!cleanup_preview(true, None));
    assert!(cleanup_preview(true, Some(dir.path())));
    let job = Job::new();
    let mut managed = job.launch(false).unwrap();
    gate.revoke();
    assert!(!gate.accepts(p));
    assert!(!cleanup_preview(true, Some(dir.path())));
    drop(job);
    managed.wait().unwrap();
    for child in &mut pair {
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
