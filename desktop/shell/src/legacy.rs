//! Intercept retired entry points before instance activation. Never forward payloads.
use sha2::{Digest, Sha256};
use std::io::Write;
use std::os::windows::io::AsRawHandle;

fn doctor() -> (i32, String) {
    let web = tauri::webview_version().is_ok_and(|v| !v.trim().is_empty());
    let worker = super::worker_image().is_ok_and(|image| {
        let Ok(file) = std::fs::File::open(image.path) else {
            return false;
        };
        let mut hash = Sha256::new();
        let mut limited = std::io::Read::take(file, 128 * 1024 * 1024 + 1);
        std::io::copy(&mut limited, &mut hash).is_ok_and(|n| n <= 128 * 1024 * 1024)
            && <[u8; 32]>::from(hash.finalize()) == image.digest
    });
    let client = wumode_core::tools::proposal::check_client().is_ok();
    let signed = super::WORKER_CERT.is_some();
    (
        if web && worker { 0 } else { 3 },
        format!(
            "WuMode · WebView2={web} Worker={worker} signedPolicy={signed} Client={client}。Client 未通过时不能受托执行，本机盘点不依赖 Client。请在执行与权限中单独核对工具与设备。"
        ),
    )
}
pub fn route() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    let head = args.next()?.to_str()?.to_ascii_lowercase();
    let explicit = head == "--legacy-assistant";
    let cmd = if explicit {
        args.next()
            .and_then(|s| s.into_string().ok())
            .unwrap_or_default()
            .to_ascii_lowercase()
    } else {
        head
    };
    let note=match cmd.as_str(){
 "doctor" if args.len()==0=>doctor(),
 "doctor"=>(2,"自检不接受额外参数。".to_owned()),
 "install"|"start"|"status"|"stop"=>(4,"原安装与常驻服务命令已退役。请打开 WuMode 桌面查看本机状态。未安装、启动或停止旧服务。".to_owned()),
 "-pair"|"-check"|"-stop"|"pair"|"connect"|"disconnect"=>(4,"旧连接入口已退役。请从受托任务核对设备配对，断开前请检查在途任务。未更改连接。".to_owned()),
 "terminal"|"chat"|"inspect"|"read"|"send"|"end"=>(4,"旧交互命令已退役。请从受托任务启动单轮、查看本机回执或取消本轮执行。旧资料保留在原位置，请用原 Windows 用户从原工具取回。未读取、发送或结束外部会话。".to_owned()),
 "" if explicit=>(4,"旧启动入口已退役。请打开 WuMode 桌面的受托任务。".to_owned()),
 _ if explicit=>(2,"未识别旧命令。请从桌面查看帮助。".to_owned()),
 _=>return None,
 };
    let mut output = std::io::stdout();
    let handle = output.as_raw_handle();
    if handle.is_null() || handle as isize == -1 {
        rfd::MessageDialog::new()
            .set_title("WuMode")
            .set_description(crate::language::text(&note.1))
            .show();
    } else {
        let _ = writeln!(output, "{}", note.1);
        let _ = output.flush();
    }
    Some(note.0)
}
