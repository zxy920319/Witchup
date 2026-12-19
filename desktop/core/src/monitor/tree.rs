//! One-time, host-rooted topology. No configurable PID, executable names,
//! paths, command lines or control handles are returned.
use super::{Serialize, SystemTime, UNIX_EPOCH, ticks};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_NO_MORE_FILES, FILETIME, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    },
    System::{
        Diagnostics::ToolHelp::*,
        SystemInformation::GetSystemTimeAsFileTime,
        Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

const LIMIT: usize = 64;
#[derive(Serialize, Debug)]
pub struct Snapshot {
    at_ms: u64,
    partial: bool,
    nodes: Vec<Node>,
}
#[derive(Serialize, Debug)]
struct Node {
    pid: u32,
    parent: Option<u32>,
    threads: u32,
}
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn birth(pid: u32) -> Option<u64> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let process = Owned(handle);
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    if unsafe { GetProcessTimes(process.0, &mut start, &mut end, &mut kernel, &mut user) } == 0
        || ticks(end) != 0
    {
        return None;
    }
    Some(ticks(start))
}

// Keep only IDs and thread counts while constructing the snapshot. Open query
// handles solely along edges reachable from the running Desktop host.
pub fn snapshot() -> Option<Snapshot> {
    let mut stamp = FILETIME::default();
    unsafe {
        GetSystemTimeAsFileTime(&mut stamp);
    }
    let at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()?;
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return None;
    }
    let table = Owned(raw);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if unsafe { Process32FirstW(table.0, &mut entry) } == 0 {
        return None;
    }
    let root = std::process::id();
    let mut root_threads = None;
    let mut children = BTreeMap::<u32, Vec<(u32, u32)>>::new();
    loop {
        let pid = entry.th32ProcessID;
        if pid == root {
            root_threads = Some(entry.cntThreads);
        } else if pid != 0 {
            children
                .entry(entry.th32ParentProcessID)
                .or_default()
                .push((pid, entry.cntThreads));
        }
        if unsafe { Process32NextW(table.0, &mut entry) } == 0 {
            if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
                return None;
            }
            break;
        }
    }
    drop(table);
    let (nodes, partial) = descendants(root, root_threads?, children, ticks(stamp), birth)?;
    Some(Snapshot {
        at_ms,
        partial,
        nodes,
    })
}
fn descendants(
    root: u32,
    threads: u32,
    mut children: BTreeMap<u32, Vec<(u32, u32)>>,
    cutoff: u64,
    mut created: impl FnMut(u32) -> Option<u64>,
) -> Option<(Vec<Node>, bool)> {
    let mut todo = VecDeque::from([(root, None, threads, 0)]);
    let mut seen = BTreeSet::new();
    let mut nodes = Vec::new();
    let mut partial = false;
    while let Some((pid, parent, threads, min_birth)) = todo.pop_front() {
        if seen.len() >= LIMIT {
            partial = true;
            break;
        }
        if !seen.insert(pid) {
            partial = true;
            continue;
        }
        // A PID reused after enumeration, or a child older than its parent,
        // cannot establish this edge. Never follow its descendants.
        let Some(start) = created(pid).filter(|time| *time >= min_birth && *time <= cutoff) else {
            parent?;
            partial = true;
            continue;
        };
        nodes.push(Node {
            pid,
            parent,
            threads,
        });
        for (child, count) in children.remove(&pid).unwrap_or_default() {
            todo.push_back((child, Some(pid), count, start));
        }
    }
    Some((nodes, partial))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_unrelated_reused_and_inaccessible_branches() {
        let graph = BTreeMap::from([
            (1, vec![(2, 3), (3, 2), (4, 1), (5, 1)]),
            (2, vec![(6, 1)]),
            (3, vec![(7, 1)]),
            (10, vec![(11, 1)]),
        ]);
        let (nodes, partial) = descendants(1, 8, graph, 100, |pid| match pid {
            1 => Some(20),
            2 => Some(30),
            3 => Some(10),
            4 => None,
            5 => Some(120),
            6 => Some(40),
            _ => panic!("unrelated process"),
        })
        .unwrap();
        assert!(partial);
        assert_eq!(nodes.iter().map(|n| n.pid).collect::<Vec<_>>(), [1, 2, 6]);
        assert_eq!(nodes[2].parent, Some(2));
    }
    #[test]
    fn bounded_and_rooted() {
        let graph = BTreeMap::from([(1, (2..1000).map(|p| (p, 1)).collect())]);
        let (nodes, partial) = descendants(1, 1, graph, 100, |_| Some(1)).unwrap();
        assert!(partial);
        assert_eq!(nodes.len(), LIMIT);
        let actual = snapshot().unwrap();
        assert_eq!(actual.nodes[0].pid, std::process::id());
        assert_eq!(actual.nodes[0].parent, None);
    }
}
