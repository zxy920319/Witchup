use super::{Desktop, VERIFIED, tray_action, update_drain};
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::Arc,
};
use tauri::{AppHandle, State, WebviewWindow};

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, Arc<Desktop>>,
    offline: bool,
    progress: tauri::ipc::Channel<String>,
) -> Result<&'static str, &'static str> {
    if VERIFIED.get() != Some(&true) || window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("请从已签名的安装版打开更新。");
    }
    let Some(release) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择已批准的 MSI 发布清单 .release.json"))
        .add_filter("发布清单", &["json"]).pick_file().await else { return Ok("已取消") };
    let package = if offline {
        let Some(file) = rfd::AsyncFileDialog::new().set_parent(&window).add_filter("Windows Installer", &["msi"])
            .pick_file().await else { return Ok("已取消") };
        Some(file)
    } else { None };
    let dir = state.dir.clone();
    let child = tauri::async_runtime::spawn_blocking(move || -> std::io::Result<_> {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let slot = dir.join(format!("installation-{}", stamp.as_nanos()));
        std::fs::create_dir(&slot)?;
        macro_rules! embed {
            ($($name:literal),*) => { $(std::fs::write(slot.join($name), include_bytes!(concat!("../../installer/", $name)))?;)* };
        }
        embed!("desktop-update.ps1", "stage-update.ps1", "switch-update.ps1",
               "check-layout.ps1", "check-machine.ps1", "check-shortcut.ps1", "update-health.ps1", "receiver-gate.ps1");
        let mut cmd = Command::new(r"C:\Program Files\PowerShell\7\pwsh.exe");
        cmd.current_dir(&slot).creation_flags(0x08000000)
            .args(["-NoProfile", "-STA", "-File", "desktop-update.ps1", "-Directory"])
            .arg(std::env::current_exe()?.parent().unwrap())
            .arg("-Release").arg(release.path())
            .arg("-DesktopPid").arg(std::process::id().to_string())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        if let Some(msi) = package { cmd.arg("-OfflineMsi").arg(msi.path()); }
        let mut child = cmd.spawn()?;
        let reader = BufReader::new(child.stdout.take().unwrap());
        for line in reader.lines() {
            match line?.trim() {
                "ready" => return Ok(Some(child)),
                "staged" => { let _ = progress.send("安装包已就绪，正在读取当前版本并等待安装确认…".into()); }
                _ => {}
            }
        }
        if child.wait()?.success() { Ok(None) } else { Err(std::io::Error::other("stage")) }
    }).await.map_err(|_| "更新助手未响应")?
        .map_err(|_| "准备失败，请检查 PowerShell 7、发布清单、网络和安装包。")?;
    let Some(mut child) = child else { return Ok("未执行安装") };
    let status = update_drain(window, state, Some(true)).await.map_err(|_| "无法暂停新任务")?;
    let a = status.activity;
    if !status.draining || a.scans || a.transfers || a.holds || a.delegations || a.approvals || a.receipts || a.unknown {
        return Err("当前仍有任务或待补报记录。请处理后重新发起更新。");
    }
    child.stdin.take().unwrap().write_all(b"install\n").map_err(|_| "更新助手已退出")?;
    tray_action(&app, "exit");
    Ok("正在退出，安装完成后将显示结果。")
}
