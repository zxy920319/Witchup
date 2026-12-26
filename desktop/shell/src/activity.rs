use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use wumode_core::cleanup::activity::{History, Watch, history};
#[derive(Default)]
pub(super) struct Tracker {
    generation: AtomicU64,
    current: Mutex<Option<Watch>>,
}
impl Tracker {
    pub(super) fn stop(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut watch) = self.current.try_lock() {
            *watch = None
        }
    }
    fn valid(&self, d: &Desktop, w: &tauri::WebviewWindow, generation: u64) -> bool {
        self.generation.load(Ordering::Acquire) == generation
            && w.label() == "main"
            && w.is_visible().unwrap_or(false)
            && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
    }
}
#[tauri::command]
pub fn stop_activity(state: State<'_, Arc<Desktop>>, window: tauri::WebviewWindow) {
    if window.label() == "main" {
        state.activity.stop()
    }
}
#[tauri::command]
pub async fn activity_history(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    entry: i64,
) -> Result<History, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || history(&d.dir, id, entry).map_err(|_| ()))
        .await
        .map_err(|_| ())?
}
#[tauri::command]
pub async fn start_activity(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    entry: i64,
) -> Result<Option<u64>, ()> {
    if window.label() != "main" {
        return Err(());
    }
    let d = state.inner().clone();
    d.activity.stop();
    let generation = d.activity.generation.load(Ordering::Acquire);
    let Some(folder) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择模型所在的原扫描根目录"))
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move||{
 let s=&d.activity;
 let valid=||s.valid(&d,&window,generation);
 if !valid(){return Err(())}
 let Some(watch)=Watch::start(&d.dir,folder.path(),id,entry,|path|valid()&&cleanup::confirm_action(&window,&format!("仅在此页最多 60 秒，每 3 秒查询以下文件是否被其他程序打开？仅在本机保存时间、次数和占用状态，不读取会话或记录进程名。\n{}",path.display()),"确认观察模型文件")).map_err(|_|())? else{return Ok(None)};
 let mut slot=s.current.try_lock().map_err(|_|())?;
 if !valid(){return Err(())}
 *slot=Some(watch);
 Ok(Some(generation))
 }).await.map_err(|_|())?
}
#[tauri::command]
pub async fn sample_activity(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    generation: u64,
) -> Result<History, ()> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let s = &d.activity;
        let valid = || s.valid(&d, &window, generation);
        if !valid() {
            return Err(());
        }
        let mut slot = s.current.try_lock().map_err(|_| ())?;
        if !valid() {
            return Err(());
        }
        let result = slot.as_mut().ok_or(())?.sample(&d.dir, valid);
        if result.is_err() || !valid() {
            *slot = None;
            return Err(());
        }
        result.map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
