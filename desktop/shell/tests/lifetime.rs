//! A separately launched fixture stays responsive across a real tray shutdown.
#![cfg(all(windows, feature = "smoke"))]
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
#[ignore = "independent tool fixture launched only by the lifetime test"]
fn tool_fixture() {
    let mut pipe = std::io::stdin().lock();
    let mut byte = [0];
    pipe.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [1]);
    std::fs::write("ready", b"ready").unwrap();
    pipe.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [2]);
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(60), "fixture timeout");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn tray_exit_leaves_independent_tool_responsive() {
    let tmp = tempfile::tempdir().unwrap();
    let mut tool = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "tool_fixture"])
        .current_dir(tmp.path())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = tool.stdin.take().unwrap();
    input.write_all(&[1]).unwrap();
    wait_for(|| tmp.path().join("ready").is_file());
    let mut desktop = Command::new(env!("CARGO_BIN_EXE_witchup-desktop"))
        .arg("--tray-lifetime")
        .current_dir(tmp.path())
        .spawn()
        .unwrap();
    wait_for(|| desktop.try_wait().unwrap().is_some());
    assert_eq!(desktop.wait().unwrap().code(), Some(114));
    assert!(tool.try_wait().unwrap().is_none());
    input.write_all(&[2]).unwrap();
    drop(input);
    wait_for(|| tool.try_wait().unwrap().is_some());
    assert!(tool.wait().unwrap().success());
}
