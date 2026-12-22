use super::*;
use std::io::Read;
use witchup_core::tools::proposal::{BatchTask, pool};
pub struct Slot {
    task: BatchTask,
    host: Arc<Desktop>,
    status: &'static str,
    count: Option<usize>,
}
impl Slot {
    pub fn invalidate_display(&self) {
        let mut job = self.host.job.lock().unwrap();
        if let Some(card) = job.card.as_mut() {
            card.invalidate_display();
            job.sequence += 1;
        }
    }
    pub fn busy(&self) -> bool {
        matches!(
            self.status,
            "queued" | "running" | "checking" | "sending" | "syncing"
        )
    }
    pub fn pause(&self, paused: bool) {
        self.host.job.lock().unwrap().paused = paused
    }
    pub fn stop(&mut self) {
        if self.status == "queued" {
            self.status = "cancelled"
        }
        if self.status == "running" {
            self.host.job.lock().unwrap().stop_proposal()
        }
    }
}
#[derive(Serialize)]
pub struct Row {
    request: String,
    ticket: String,
    tool: &'static str,
    status: &'static str,
    count: Option<usize>,
    card: Option<Card>,
    recipient: Option<String>,
}
pub fn snapshot(j: &Job) -> (Vec<Row>, u64) {
    let mut seq = j.sequence;
    let rows = j
        .batch
        .iter()
        .map(|slot| {
            let p = slot.task.summary();
            let host = slot.host.job.lock().unwrap();
            seq += host.sequence;
            Row {
                request: p.request.clone(),
                ticket: p.ticket.clone(),
                tool: p.tool,
                status: slot.status,
                count: slot.count,
                card: host.card.as_ref().map(Card::for_view),
                recipient: slot.task.recipient().map(str::to_owned),
            }
        })
        .collect();
    (rows, seq)
}
pub fn load(d: Arc<Desktop>) {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let tasks = std::io::stdin()
            .take(65537)
            .read_to_end(&mut bytes)
            .ok()
            .and_then(|_| BatchTask::parse(&bytes).ok());
        let mut j = d.job.lock().unwrap();
        j.schedule_error = tasks.is_none();
        for task in tasks.unwrap_or_default() {
            let host = Arc::new(Desktop {
                observer: Default::default(),
                editor: Default::default(),
                local_task: Default::default(),
                dir: d.dir.clone(),
                job: Mutex::default(),
                monitor: Mutex::default(),
                duplicate_report: Mutex::default(),
                tree_query: Mutex::default(),
                model_query: Mutex::default(),
                cpu_request: Mutex::default(),
                rebuilding: Default::default(),
                revoked: Mutex::default(),
                background: Mutex::default(),
                processes: Default::default(),
                resident: Default::default(),
                docker: Default::default(),
                activity: Default::default(),
                explain: Default::default(),
                candidates: Mutex::default(),
                app_generation: Default::default(),
                cleanup: Mutex::default(),
            });
            j.batch.push(Slot {
                task,
                host,
                status: "new",
                count: None,
            })
        }
        j.sequence += 1;
    });
}
fn perform(d: &Desktop, index: usize) {
    let (host, task) = {
        let mut j = d.job.lock().unwrap();
        if j.paused || j.draining() || j.quitting || j.batch[index].status != "queued" {
            if j.batch[index].status == "queued" {
                j.batch[index].status = "ready";
                j.sequence += 1
            }
            return;
        }
        j.sequence += 1;
        let slot = &mut j.batch[index];
        slot.status = "running";
        let mut card = Card::new();
        card.request = slot.task.summary().request.clone();
        slot.host.job.lock().unwrap().card = Some(card);
        (slot.host.clone(), slot.task.clone())
    };
    let Some(phase) = task.execute(&d.dir, &*host).unwrap_or(Some(Phase::Unknown)) else {
        let mut j = d.job.lock().unwrap();
        let slot = &mut j.batch[index];
        slot.status = if host.cancelled() {
            "cancelled"
        } else {
            "blocked"
        };
        slot.count = None;
        host.job.lock().unwrap().card = None;
        j.sequence += 1;
        return;
    };
    host.display(phase);
    let mut j = d.job.lock().unwrap();
    j.batch[index].status = "finished";
    if matches!(phase, Phase::Unknown | Phase::StoppedPending) {
        for slot in &mut j.batch {
            if slot.status == "queued" {
                slot.status = "blocked";
                slot.count = None;
            }
        }
    }
    j.sequence += 1;
}
fn visible(w: &tauri::WebviewWindow) -> bool {
    crate::product_enabled() && w.label() == "main" && w.is_visible().unwrap_or(false)
}
#[tauri::command]
pub fn batch_start(state: State<Arc<Desktop>>, window: tauri::WebviewWindow, limit: usize) -> bool {
    if !(1..=2).contains(&limit) || !visible(&window) {
        return false;
    }
    let d = state.inner().clone();
    let mut j = d.job.lock().unwrap();
    if j.paused || j.draining() || j.quitting || j.backup_review_stop.is_some() || j.delegated() {
        return false;
    }
    if j.batch.iter().any(|slot| {
        slot.status == "uncertain"
            || slot
                .host
                .job
                .lock()
                .unwrap()
                .card
                .as_ref()
                .is_some_and(|c| matches!(c.phase, Phase::Unknown | Phase::StoppedPending))
    }) {
        return false;
    }
    let indices: Vec<_> = j
        .batch
        .iter_mut()
        .enumerate()
        .filter_map(|(i, s)| {
            if s.status != "ready" {
                return None;
            }
            s.status = "queued";
            Some(i)
        })
        .collect();
    if indices.is_empty() {
        return false;
    }
    j.sequence += 1;
    drop(j);
    std::thread::spawn(move || pool(indices.len(), limit, |i| perform(&d, indices[i])));
    true
}
#[tauri::command]
pub fn batch_action(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: String,
    action: String,
    proof: Option<String>,
) -> bool {
    if !visible(&window) {
        return false;
    }
    let d = state.inner().clone();
    let mut j = d.job.lock().unwrap();
    if j.quitting
        || (j.paused && action != "stop_proposal")
        || (j.draining() && matches!(action.as_str(), "handoff" | "check"))
    {
        return false;
    }
    let Some(index) = j
        .batch
        .iter()
        .position(|s| s.task.summary().request == request)
    else {
        return false;
    };
    j.sequence += 1;
    let slot = &mut j.batch[index];
    let mut task = slot.task.clone();
    let host = slot.host.clone();
    let phase = host.job.lock().unwrap().card.as_ref().map(|c| c.phase);
    match action.as_str() {
        "check" if matches!(slot.status, "new" | "blocked" | "ready") => slot.status = "checking",
        "approve_proposal" if slot.status == "running" => {
            return host.job.lock().unwrap().card.as_mut().is_some_and(|c| {
                c.preview
                    .as_ref()
                    .zip(proof.as_ref())
                    .is_some_and(|(p, key)| p.accepts(key))
                    && c.approve(&request)
            });
        }
        "stop_proposal" if matches!(slot.status, "running" | "queued") => {
            slot.stop();
            return true;
        }
        "sync_stop" if slot.status == "finished" && phase == Some(Phase::StoppedPending) => {
            slot.status = "syncing"
        }
        "handoff"
            if slot.status == "finished"
                && phase == Some(Phase::Stopped)
                && task.recipient().is_some() =>
        {
            slot.status = "sending"
        }
        _ => return false,
    }
    drop(j);
    std::thread::spawn(move || {
        let mut count = None;
        let status = match action.as_str() {
            "check" => {
                count = task.check().ok();
                if count.is_some() { "ready" } else { "blocked" }
            }
            "sync_stop" => {
                host.display(task.reconcile_stop(&d.dir).unwrap_or(Phase::StoppedPending));
                "finished"
            }
            _ => {
                let prompt = format!(
                    "交接工单 {} 给会话 {}？将释放本次执行，需由对方核对接收。",
                    task.summary().ticket,
                    task.recipient().unwrap()
                );
                if rfd::MessageDialog::new()
                    .set_title("确认任务交接")
                    .set_description(prompt)
                    .set_buttons(rfd::MessageButtons::OkCancel)
                    .show()
                    != rfd::MessageDialogResult::Ok
                    || !visible(&window)
                    || {
                        let j = d.job.lock().unwrap();
                        j.paused || j.quitting || j.draining()
                    }
                {
                    "finished"
                } else if task.transfer(&d.dir).is_ok() {
                    "sent"
                } else {
                    "uncertain"
                }
            }
        };
        let mut j = d.job.lock().unwrap();
        let slot = &mut j.batch[index];
        slot.status = status;
        if action == "check" {
            slot.task = task;
            slot.count = count
        }
        j.sequence += 1;
    });
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_pool_limits() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        for limit in [1, 2, 3] {
            let current = AtomicUsize::new(0);
            let peak = AtomicUsize::new(0);
            let total = AtomicUsize::new(0);
            let barrier = std::sync::Barrier::new(limit);
            assert_eq!(
                pool(4, limit, |_| {
                    let n = current.fetch_add(1, SeqCst) + 1;
                    peak.fetch_max(n, SeqCst);
                    total.fetch_add(1, SeqCst);
                    barrier.wait();
                    current.fetch_sub(1, SeqCst);
                }),
                limit != 3
            );
            assert_eq!(total.load(SeqCst), if limit == 3 { 0 } else { 4 });
            assert_eq!(peak.load(SeqCst), if limit == 3 { 0 } else { limit })
        }
    }
}
