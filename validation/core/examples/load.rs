//! A single-process, warm-cache baseline. Timings are observations, not gates.
use sha2::{Digest, Sha256};
use std::{
    fs,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{ProcessStatus::*, Threading::*},
};
fn counters() -> (u64, usize, u64, u64) {
    unsafe {
        let handle = GetCurrentProcess();
        let mut io = IO_COUNTERS::default();
        let mut mem = PROCESS_MEMORY_COUNTERS::default();
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        assert_ne!(GetProcessIoCounters(handle, &mut io), 0);
        assert_ne!(
            K32GetProcessMemoryInfo(
                handle,
                &mut mem,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32
            ),
            0
        );
        assert_ne!(
            GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user),
            0
        );
        let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64;
        (
            ticks(kernel) + ticks(user),
            mem.WorkingSetSize,
            io.ReadTransferCount,
            io.WriteTransferCount,
        )
    }
}
fn measure(name: &str, work: impl FnOnce() -> usize) {
    let before = counters();
    let start = Instant::now();
    let count = work();
    let ms = start.elapsed().as_secs_f64() * 1000.;
    let after = counters();
    println!(
        "{name}: n={count} wall_ms={ms:.2} cpu_ms={:.2} ws_MiB={:.2} read={} write={} units/s={:.1}",
        (after.0 - before.0) as f64 / 10000.,
        after.1 as f64 / 1048576.,
        after.2 - before.2,
        after.3 - before.3,
        count as f64 * 1000. / ms
    );
}
fn main() {
    let tmp = tempfile::tempdir().unwrap();
    let files: Vec<_> = (0..512).map(|i| tmp.path().join(i.to_string())).collect();
    for f in &files {
        fs::write(f, [7u8; 65536]).unwrap();
    }
    for (name, delay) in [("open", 10), ("hidden", 100)] {
        measure(name, || {
            let start = Instant::now();
            let mut wakes = 0;
            while start.elapsed() < Duration::from_secs(1) {
                thread::sleep(Duration::from_millis(delay));
                std::hint::black_box(counters());
                wakes += 1;
            }
            wakes
        });
    }
    let scan = |slice: &[std::path::PathBuf]| {
        slice
            .iter()
            .filter(|p| p.metadata().unwrap().is_file())
            .count()
    };
    measure("page", || scan(&files[..32]));
    measure("full", || scan(&files));
    for p in &files[..16] {
        fs::write(p, [8u8; 65536]).unwrap();
    }
    measure("delta-known", || scan(&files[..16]));
    let hash = || {
        for path in &files {
            let _ = std::hint::black_box(Sha256::digest(fs::read(path).unwrap()));
        }
        files.len()
    };
    measure("hash", hash);
    fs::write(tmp.path().join("unit.rs"), "pub fn value() -> u8 { 42 }").unwrap();
    let mut compiler = Command::new("rustc")
        .current_dir(tmp.path())
        .args(["--crate-type=lib", "unit.rs"])
        .spawn()
        .unwrap();
    measure("hash+compile", hash);
    assert!(compiler.wait().unwrap().success());
}
