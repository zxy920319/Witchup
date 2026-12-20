//! User-requested, one-shot directory counts. Never return PIDs or image paths.
use super::Inventory;
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::{
        ProcessStatus::K32EnumProcesses,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};

fn image(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buffer = [0u16; 2048];
    let mut size = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size) };
    let mut exit = 0;
    let alive =
        unsafe { windows_sys::Win32::System::Threading::GetExitCodeProcess(handle, &mut exit) }
            != 0
            && exit == 259;
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 || !alive {
        return None;
    }
    String::from_utf16(&buffer[..size as usize]).ok()
}

fn directory(path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    if !path.is_absolute()
        || path.parent().is_none()
        || path.components().any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    Some(PathBuf::from(path.to_str()?.to_lowercase()))
}

fn add(counts: &mut BTreeMap<PathBuf, u32>, path: &str) {
    let Some(exe) = directory(path) else { return };
    for parent in exe.ancestors().skip(1) {
        if let Some(n) = counts.get_mut(parent) {
            *n += 1;
        }
    }
}

pub(super) fn sample(report: &mut Inventory, live: impl Fn() -> bool) -> Result<(), ()> {
    if !live() {
        return Err(());
    }
    let mut counts = report
        .rows
        .iter()
        .filter_map(|row| Some((directory(row.location.as_deref()?)?, 0)))
        .collect::<BTreeMap<_, _>>();
    report.sampled = true;
    if counts.is_empty() {
        return Ok(());
    }
    let mut pids = vec![0u32; 8192];
    let capacity = size_of_val(pids.as_slice()) as u32;
    let mut used = 0;
    if unsafe { K32EnumProcesses(pids.as_mut_ptr(), capacity, &mut used) } == 0 || used > capacity {
        return Err(());
    }
    report.incomplete = used == capacity;
    for (index, pid) in pids[..used as usize / 4].iter().enumerate() {
        if index % 16 == 0 && !live() {
            return Err(());
        }
        if *pid == 0 {
            continue;
        }
        if let Some(path) = image(*pid) {
            add(&mut counts, &path);
        } else {
            report.incomplete = true;
        }
    }
    for row in &mut report.rows {
        row.observed = row
            .location
            .as_deref()
            .and_then(directory)
            .and_then(|d| counts.get(&d).copied());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directory_matches_are_bounded_and_revocable() {
        let dir = directory(r"C:\demo\中文").unwrap();
        let mut counts = BTreeMap::from([(dir.clone(), 0)]);
        add(&mut counts, r"C:\DEMO\中文2\one.exe");
        add(&mut counts, r"C:\demo\中文\..\other\one.exe");
        add(&mut counts, r"C:\DEMO\中文\bin\one.exe");
        assert_eq!(counts[&dir], 1);
        assert!(directory(r"C:\").is_none());
        assert!(sample(&mut Inventory::default(), || false).is_err());
    }
    #[test]
    #[ignore = "controlled child waits for parent pipe closure"]
    fn usage_child() {
        let mut buf = String::new();
        std::io::stdin().read_line(&mut buf).unwrap();
    }
    #[test]
    fn observes_only_the_test_image_then_exit() {
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        let exe = std::env::current_exe().unwrap();
        let mut child = Command::new(&exe)
            .creation_flags(0x08000000)
            .env_clear()
            .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
            .args([
                "--ignored",
                "--exact",
                "applications::usage::tests::usage_child",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let path = image(pid);
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        let mut counts = BTreeMap::from([(
            directory(exe.parent().unwrap().to_str().unwrap()).unwrap(),
            0,
        )]);
        add(&mut counts, &path.unwrap());
        assert_eq!(counts.values().copied().sum::<u32>(), 1);
        // A refresh starts from an empty map. A stale PID or previous
        // directory count is never used as evidence for the next sample.
        assert!(image(pid).is_none());
    }
}
