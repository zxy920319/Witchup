use super::*;
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::*,
    core::{HSTRING, IInspectable},
};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{Power::*, SystemInformation::GetTickCount, Threading::GetSystemTimes},
    UI::{Input::KeyboardAndMouse::*, Shell::*},
};

pub fn quiet() -> bool {
    let mut state = 0;
    unsafe {
        SHQueryUserNotificationState(&mut state) < 0
            || !matches!(state, QUNS_ACCEPTS_NOTIFICATIONS | QUNS_APP)
    }
}
#[derive(Default)]
pub struct Idle {
    last: Option<(u64, u64)>,
    disk: Option<DiskLoad>,
}
impl Idle {
    pub fn ready(&mut self) -> bool {
        if self.disk.get_or_insert_with(DiskLoad::new).busy() {
            return false;
        }
        let mut input = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let mut power = SYSTEM_POWER_STATUS::default();
        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
        unsafe {
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
                return false;
            }
            let total = ticks(kernel) + ticks(user);
            let free = ticks(idle);
            let Some((old, old_free)) = self.last.replace((total, free)) else {
                return false;
            };
            if total <= old || free.saturating_sub(old_free) < (total - old) / 4 {
                return false;
            }
            if GetSystemPowerStatus(&mut power) != 0
                && power.ACLineStatus == 0
                && (power.BatteryLifePercent <= 20 || power.SystemStatusFlag == 1)
            {
                return false;
            }
            if GetLastInputInfo(&mut input) == 0
                || GetTickCount().wrapping_sub(input.dwTime) < 300_000
            {
                return false;
            }
            let mut state = 0;
            SHQueryUserNotificationState(&mut state) >= 0
                && matches!(
                    state,
                    QUNS_ACCEPTS_NOTIFICATIONS | QUNS_NOT_PRESENT | QUNS_APP
                )
        }
    }
}

pub fn show_report(app: &AppHandle) {
    show(app);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.eval("window.dispatchEvent(new Event('wumode-patrol'))");
    }
}
pub fn toast(
    app: &AppHandle,
    level: u8,
    summary: &str,
) -> windows::core::Result<ToastNotification> {
    let doc = XmlDocument::new()?;
    let title = if level==1 {"Worktree 巡检"} else if level >= 3 {
        "磁盘空间严重异常"
    } else {
        "空间变化提醒"
    };
    // Never put local paths on the lock screen.
    let title = crate::language::text(title).replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let body = crate::language::text(summary)
        .chars()
        .take(150)
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    doc.LoadXml(&HSTRING::from(format!(r#"<toast><visual><binding template="ToastGeneric"><text>{title}</text><text>{body}</text></binding></visual></toast>"#)))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    toast.SetTag(&HSTRING::from(if level==1 {"worktrees"}else{"patrol"}))?;
    let handle = app.clone();
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
        move |_, _| {
            let target = handle.clone();
            let _ = handle.run_on_main_thread(move || show_report(&target));
            Ok(())
        },
    ))?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
        app.config().identifier.as_str(),
    ))?;
    if notifier.Setting()? != NotificationSetting::Enabled {
        return Err(windows::core::Error::from(
            windows::Win32::Foundation::E_ACCESSDENIED,
        ));
    }
    notifier.Show(&toast)?;
    Ok(toast)
}
use windows_sys::Win32::System::Performance::*;
struct DiskLoad(PDH_HQUERY, PDH_HCOUNTER);
impl DiskLoad {
    fn new() -> Self {
        let mut counters = Self(std::ptr::null_mut(), std::ptr::null_mut());
        unsafe {
            if PdhOpenQueryW(std::ptr::null(), 0, &mut counters.0) == 0 {
                let key = windows_sys::w!(r"\PhysicalDisk(_Total)\% Disk Time");
                PdhAddEnglishCounterW(counters.0, key, 0, &mut counters.1);
            }
        }
        counters
    }
    fn busy(&self) -> bool {
        let mut sample = PDH_FMT_COUNTERVALUE::default();
        unsafe {
            !self.1.is_null()
                && PdhCollectQueryData(self.0) == 0
                && PdhGetFormattedCounterValue(
                    self.1,
                    PDH_FMT_DOUBLE,
                    std::ptr::null_mut(),
                    &mut sample,
                ) == 0
                && matches!(
                    sample.CStatus,
                    PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
                )
                && sample.Anonymous.doubleValue >= 75.
        }
    }
}
impl Drop for DiskLoad {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                PdhCloseQuery(self.0);
            }
        }
    }
}
