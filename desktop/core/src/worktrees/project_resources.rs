//! On-demand host samples. Keep one row per PID and creation time, even
//! when both an execution and a project-local executable identify it.
use super::*;

// Match historical as well as running turns. A released checkout can still
// have a live process, but a reused PID is never evidence for the old turn.
type TaskMap = BTreeMap<(u32, String), Vec<(usize, String, bool)>>;
fn attribute(roots: &[PathBuf], image: &Path, task: &[usize]) -> Vec<usize> {
    let mut owners = task.iter().copied().collect::<BTreeSet<_>>();
    let image = norm(image);
    let paths = roots
        .iter()
        .enumerate()
        .filter(|(_, r)| image.starts_with(r));
    if let Some((i, _)) = paths.max_by_key(|(_, p)| p.components().count()) {
        owners.insert(i);
    }
    owners.into_iter().collect()
}
fn tree_labels(indices: &[usize], roots: &[PathBuf]) -> Vec<String> {
    indices.iter().map(|&i| display(&roots[i])).collect()
}
pub fn sample(
    state: &Path,
    project: &str,
    grants: &[PathBuf],
    live: impl Fn() -> bool,
) -> crate::Result<Value> {
    let groups = list(state)?;
    let target = groups
        .iter()
        .find(|g| g["id"] == project && project != "unknown")
        .ok_or("请重新扫描")?;
    let mut roots = vec![];
    let mut wanted = BTreeSet::new();
    let mut tasks = TaskMap::new();
    let _ledger = crate::coordinator::Ledger::open(state)?;
    let c = db(state)?;
    let mut q = c.prepare(
        "SELECT t.pid,t.birth,substr(hex(t.execution),1,12),a.released IS NOT NULL FROM checkout_assignments a JOIN turns t USING(execution)
        WHERE a.root=? AND t.pid IS NOT NULL AND t.birth IS NOT NULL",
    )?;
    for g in &groups {
        for tree in g["trees"]
            .as_array()
            .ok_or("索引异常")?
            .iter()
            .filter(|t| t["verified"] == true)
        {
            if !live() {
                return Err("已取消".into());
            }
            let p = path(&tree["path"]);
            if !grants.iter().any(|r| p.starts_with(norm(r))) {
                continue;
            }
            let Ok(pins) = crate::scan::local_directory(&p) else {
                continue;
            };
            if !key(&p).is_ok_and(|id| json!(id) == tree["identity"]) {
                continue;
            }
            let identity = crate::review::checkout_identity(pins.last().ok_or("目录失效")?)?;
            let i = roots.len();
            for pair in q.query_map([identity], |r| {
                Ok((
                    (r.get(0)?, r.get::<_, u64>(1)?.to_string()),
                    r.get(2)?,
                    r.get(3)?,
                ))
            })? {
                let (identity, task, released) = pair?;
                tasks.entry(identity).or_default().push((i, task, released));
            }
            if g["id"] == project {
                wanted.insert(i);
            }
            roots.push(p);
        }
    }
    if wanted.is_empty() {
        return Err("目录授权或身份已变化，请重新扫描".into());
    }
    let (rows, ports, total) = crate::processes::project_sample(state, &live)?;
    let time = now();
    let (processes, known) = process_rows(&roots, &wanted, &tasks, rows);
    let containers = crate::tools::docker::project_bindings(&roots, &live)
        .ok()
        .map(|items| container_rows(&roots, &wanted, items));
    if !live() {
        return Err("已取消".into());
    }
    Ok(
        json!({"project":project,"scan":target["time"],"time":time,"processes":processes,"portsComplete":ports,
        "unknown":total.saturating_sub(known),"containers":containers}),
    )
}
#[test]
fn shared_and_unknown_are_not_charged_twice() {
    let roots = [PathBuf::from("a"), PathBuf::from("b")];
    assert_eq!(attribute(&roots, Path::new("a/bin"), &[0, 0]), [0]);
    assert_eq!(attribute(&roots, Path::new("b/service"), &[0]), [0, 1]);
    assert!(attribute(&roots, Path::new("other/service"), &[]).is_empty());
}

fn process_rows(
    roots: &[PathBuf],
    wanted: &BTreeSet<usize>,
    tasks: &TaskMap,
    rows: Vec<(PathBuf, Value)>,
) -> (Vec<Value>, usize) {
    let mut known = BTreeSet::new();
    let mut processes = vec![];
    for (image, mut row) in rows {
        let pid = (number(&row["pid"]) as u32, text(&row["birth"]).to_owned());
        let refs = tasks.get(&pid).map(Vec::as_slice).unwrap_or_default();
        let indices = refs.iter().map(|r| r.0).collect::<Vec<_>>();
        let owners = attribute(roots, &image, &indices);
        if owners.is_empty() || !known.insert(pid) || !owners.iter().any(|i| wanted.contains(i)) {
            continue;
        }
        row["owners"] = json!(tree_labels(&owners, roots));
        row["shared"] = json!(owners.len() > 1);
        row["evidence"] = json!(if refs.is_empty() {
            "程序路径"
        } else if refs.iter().all(|r| r.2) {
            "任务已释放工作树，进程仍在运行（已核对创建时间）"
        } else {
            "任务登记与进程创建时间"
        });
        if !refs.is_empty() {
            row["task"] = json!(
                refs.iter()
                    .map(|r| r.1.as_str())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join("、")
            );
        }
        processes.push(row);
    }

    (processes, known.len())
}
fn container_rows(
    roots: &[PathBuf],
    wanted: &BTreeSet<usize>,
    items: Vec<(String, Vec<usize>)>,
) -> Vec<Value> {
    items
        .into_iter()
        .filter(|(_, ids)| ids.iter().any(|i| wanted.contains(i)))
        .map(|(id, ids)| json!({"id":id,"shared":ids.len()>1,"owners":tree_labels(&ids,roots)}))
        .collect::<Vec<_>>()
}
#[test]
fn reused_pid_and_shared_service_are_not_charged_to_each_owner() {
    let roots = [PathBuf::from("a"), PathBuf::from("b")];
    let wanted = BTreeSet::from([0]);
    let tasks = BTreeMap::from([(
        (52, "original".into()),
        vec![(0, "A".into(), true), (1, "B".into(), true)],
    )]);
    let row = |b: &str| (PathBuf::from("host/service"), json!({"pid":52,"birth":b}));
    let (rows, n) = process_rows(
        &roots,
        &wanted,
        &tasks,
        vec![row("reused"), row("original"), row("original")],
    );
    assert_eq!((rows.len(), n), (1, 1));
    assert_eq!(rows[0]["shared"], true);
    assert_eq!(rows[0]["birth"], "original");
    assert_eq!(rows[0]["task"], "A、B");
    assert!(text(&rows[0]["evidence"]).contains("仍在运行"));
    let containers = container_rows(
        &roots,
        &wanted,
        vec![("common".into(), vec![0, 1]), ("other".into(), vec![1])],
    );
    assert_eq!(containers.len(), 1);
    assert_eq!(containers[0]["shared"], true);
    assert!(containers[0].get("pid").is_none());
}
