//! Native confirmation for a bounded set of folders. Keep unrelated prompts unchanged.
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

const LIST: i32 = 101;

fn lines(names: &[String]) -> Result<Vec<u16>, String> {
    if !(1..=wumode_core::saved::MAX_CHOICES).contains(&names.len())
        || names.iter().any(|name| {
            name.is_empty()
                || name.encode_utf16().count() > 1400
                || name.chars().any(|c| {
                    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        })
    {
        return Err("无法完整显示目录，请检查路径长度和特殊字符。".into());
    }
    Ok(names.join("\r\n").encode_utf16().chain([0]).collect())
}

// Standard DLGTEMPLATE. Each item starts on a DWORD boundary. Only fixed UI
// strings enter the template; paths are placed in the read-only edit control.
fn template(count: usize, save: bool, detail: &str) -> Vec<u32> {
    let mut words = Vec::<u16>::new();
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let style =
        WS_POPUP | WS_CAPTION | WS_SYSMENU | (DS_SETFONT | DS_CENTER | DS_MODALFRAME) as u32;
    words.extend([
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        4,
        0,
        0,
        326,
        204,
        0,
        0,
    ]);
    words.extend(wide(&crate::language::text(if save {
        "加入常用目录"
    } else {
        "确认扫描范围"
    })));
    words.push(10);
    words.extend(wide("Microsoft YaHei UI"));
    let mut item = |class: u16, id: i32, rect: [u16; 4], flags: u32, text: &str| {
        if words.len() % 2 != 0 {
            words.push(0)
        }
        let style = WS_CHILD | WS_VISIBLE | flags;
        words.extend([style as u16, (style >> 16) as u16, 0, 0]);
        words.extend(rect);
        words.extend([id as u16, 0xffff, class]);
        words.extend(wide(&crate::language::text(text)));
        words.push(0);
    };
    item(
        0x82,
        100,
        [10, 9, 306, 25],
        0,
        &if count == 0 { detail.to_owned() } else { crate::language::text("{count} 个目录 · {detail}").replacen("{count}", &count.to_string(), 1).replacen("{detail}", &crate::language::text(detail), 1) },
    );
    item(
        0x80,
        IDCANCEL,
        [178, 175, 62, 20],
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        "取消",
    );
    item(
        0x80,
        IDOK,
        [246, 175, 70, 20],
        WS_TABSTOP,
        if save {
            "加入常用目录"
        } else {
            "开始扫描"
        },
    );
    item(
        0x81,
        LIST,
        [10, 35, 306, 132],
        WS_BORDER | WS_VSCROLL | WS_TABSTOP | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
        "",
    );
    words.push(0);
    words
        .chunks_exact(2)
        .map(|p| u32::from(p[0]) | (u32::from(p[1]) << 16))
        .collect()
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                // DialogBoxIndirectParamW is synchronous. Verify the whole list
                // survived Windows control initialization before accepting input.
                let text = &*(l as *const Vec<u16>);
                let mut actual = vec![0u16; text.len() + 1];
                if SetDlgItemTextW(hwnd, LIST, text.as_ptr()) == 0
                    || GetDlgItemTextW(hwnd, LIST, actual.as_mut_ptr(), actual.len() as i32)
                        as usize
                        != text.len() - 1
                    || actual[..text.len()] != text[..]
                {
                    EndDialog(hwnd, -2);
                }
                1
            }
            WM_COMMAND if w == IDOK as usize || w == IDCANCEL as usize => {
                EndDialog(hwnd, w as isize);
                1
            }
            WM_CLOSE => {
                EndDialog(hwnd, IDCANCEL as isize);
                1
            }
            _ => 0,
        }
    }
}

pub(super) fn confirm(
    window: &tauri::WebviewWindow,
    names: &[String],
    save: bool,
    detail: &str,
) -> Result<bool, String> {
    display(window, lines(names)?, template(names.len(), save, detail))
}

pub(super) fn confirm_once(
    window: &tauri::WebviewWindow,
    root: &std::path::Path,
    excluded: &[std::path::PathBuf],
) -> Result<bool, String> {
    let path = |p: &std::path::Path| p.to_str().map(str::to_owned).ok_or("目录名称无法完整显示");
    let mut names = vec![format!("扫描范围    {}", path(root)?)];
    for p in excluded {
        names.push(format!("不扫描        {}", path(p)?));
    }
    let detail = format!("仅扫描一次 · 1 个目录，排除 {} 个子目录。不会保存到常用目录。", excluded.len());
    display(window, lines(&names)?, template(0, false, &detail))
}

fn display(window: &tauri::WebviewWindow, text: Vec<u16>, template: Vec<u32>) -> Result<bool, String> {
    let owner = window.hwnd().map_err(|_| "请重新打开主窗口")?;
    let response = unsafe {
        DialogBoxIndirectParamW(
            std::ptr::null_mut(),
            template.as_ptr().cast(),
            owner.0,
            Some(dialog),
            std::ptr::addr_of!(text) as isize,
        )
    };
    match response as i32 {
        IDOK => Ok(true),
        IDCANCEL => Ok(false),
        _ => Err("无法完整显示目录确认窗口，请重试。".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_list_displays_all_64_long_paths() {
        let names: Vec<_> = (0..64)
            .map(|i| format!(r"D:\{}\{}", i, "字".repeat(1370)))
            .collect();
        let data = lines(&names).unwrap();
        for save in [true, false] {
            let t = template(names.len(), save, "仅测试");
            unsafe {
                let hwnd = CreateDialogIndirectParamW(
                    std::ptr::null_mut(),
                    t.as_ptr().cast(),
                    std::ptr::null_mut(),
                    Some(dialog),
                    std::ptr::addr_of!(data) as isize,
                );
                assert!(!hwnd.is_null());
                let mut actual = vec![0u16; data.len()];
                GetDlgItemTextW(hwnd, LIST, actual.as_mut_ptr(), actual.len() as i32);
                DestroyWindow(hwnd);
                assert!(actual == data, "the native list truncated the scope");
            }
        }
    }
    #[test]
    fn keeps_long_lists_intact_and_rejects_misleading_labels() {
        let names: Vec<_> = (0..32)
            .map(|i| format!(r"D:\项目{}\{}", i, "a".repeat(1370)))
            .collect();
        let data = lines(&names).unwrap();
        assert!(data.len() > 32768);
        assert_eq!(
            String::from_utf16(&data[..data.len() - 1]).unwrap(),
            names.join("\r\n")
        );
        for bad in ["", "a\nb", "a\0b", "a\u{202e}b"] {
            assert!(lines(&[bad.into()]).is_err());
        }
        assert!(lines(&vec!["x".into(); 513]).is_err());
    }
}
