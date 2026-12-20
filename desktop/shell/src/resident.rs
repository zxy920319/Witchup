use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use witchup_core::resident::{Loaded, loaded};
#[derive(Default)]
pub(super) struct Session {
    next: AtomicU64,
    loaded: Mutex<Option<Loaded>>,
    operation: Mutex<()>,
}
impl Session {
    pub(super) fn clear(&self) {
        self.next.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut slot) = self.loaded.lock() {
            *slot = None
        }
    }
    fn valid(&self, d: &Desktop, w: &tauri::WebviewWindow, id: u64) -> bool {
        w.label() == "main"
            && w.is_visible().unwrap_or(false)
            && self.next.load(Ordering::Acquire) == id
            && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
    }
}
#[tauri::command]
pub fn close_models(state: State<'_, Arc<Desktop>>, window: tauri::WebviewWindow) {
    if window.label() == "main" {
        state.resident.clear()
    }
}
#[tauri::command]
pub async fn read_models(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<(u64, Vec<witchup_core::resident::Resident>)>, ()> {
    let d = state.inner().clone();
    if window.label() != "main" {
        return Err(());
    }
    d.resident.clear();
    let id = d.resident.next.load(Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        let s = &d.resident;
        let _lock = s.operation.try_lock().map_err(|_| ())?;
        let valid = || s.valid(&d, &window, id);
        if !valid()
            || !cleanup::confirm_action(
                &window,
                "仅本次向本机 Ollama 查询驻留模型、摘要和内存？不发送提示词，不下载或卸载。",
                windows_sys::w!("查询本机模型"),
            )
            || !valid()
        {
            return Ok(None);
        }
        let view = loaded().map_err(|_| ())?;
        let rows = view.models.clone();
        let mut slot = s.loaded.lock().map_err(|_| ())?;
        if s.next.load(Ordering::Acquire) != id {
            return Ok(None);
        }
        *slot = Some(view);
        Ok(Some((id, rows)))
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
pub async fn unload_model(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    generation: u64,
    index: usize,
) -> Result<&'static str, ()> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move||{
 let s=&d.resident;
 let _lock=s.operation.try_lock().map_err(|_|())?;
 let valid=||s.valid(&d,&window,generation)&&d.job.lock().is_ok_and(|j|!j.delegated());
 if !valid(){return Err(())}
 let view=s.loaded.lock().map_err(|_|())?.take().ok_or(())?;
 view.unload(&d.dir,index,valid,|row|cleanup::confirm_action(&window,&format!("请求本机 Ollama 从内存卸载 {}？无法检查其他程序的推理状态。仅当你确认没有其他程序使用此模型时继续，否则请取消。保留文件和服务。\n摘要 {}",row.name,row.digest),windows_sys::w!("确认卸载驻留模型"))).map_err(|_|())
 }).await.map_err(|_|())?
}
