//! Render application-owned labels at the boundary, never command or database keys.
use crate::Desktop;
use std::collections::BTreeMap;
use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicBool, Ordering},
};
use tauri::{State, WebviewWindow, menu::Menu};

static ENGLISH: AtomicBool = AtomicBool::new(false);
static TEXT: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("en.json")).expect("validated native catalog")
});

const TRAY: [(&str, &str); 8] = [
    ("open", "打开 WuMode / Open WuMode"),
    ("scan", "选择目录盘点（仅文件属性）…"),
    ("patrol", "自动巡检与空间提醒"),
    ("stop_monitor", "停止系统监控"),
    ("pause", "暂停新任务"),
    ("cancel", "取消当前扫描"),
    ("stop_turn", "停止本次受托任务"),
    ("exit", "退出 WuMode / Quit WuMode"),
];

pub fn text(original: impl AsRef<str>) -> String {
    let source = original.as_ref();
    if !ENGLISH.load(Ordering::Relaxed) {
        return source.to_owned();
    }
    source.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

fn line(source: &str) -> String {
    if let Some(value) = TEXT.get(source) {
        return value.to_string();
    }
    // Preserve unrecognized data, paths and opaque preview lines verbatim.
    if !source
        .chars()
        .any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
    {
        return source.to_owned();
    }
    for (pattern, translation) in TEXT.iter() {
        if let Some(rendered) = interpolate(source, pattern, translation) {
            return rendered;
        }
    }
    source.to_owned()
}

// Only substitute whole lines with unambiguous delimiters, matching slot
// order and a substantial fixed label. Never recursively translate the values.
fn interpolate(source: &str, pattern: &str, translation: &str) -> Option<String> {
    let (prefix, mut rest) = pattern.split_once('{')?;
    if prefix.chars().count() < 3 || !source.starts_with(prefix) {
        return None;
    }
    let mut input = &source[prefix.len()..];
    let mut output = String::new();
    let mut translated = translation;
    loop {
        let (slot, tail) = rest.split_once('}')?;
        let (before, after) = translated.split_once('{')?;
        let (other, next) = after.split_once('}')?;
        if slot != other {
            return None;
        }
        output.push_str(before);
        if let Some((separator, remainder)) = tail.split_once('{') {
            if separator.is_empty() || separator.trim().is_empty() {
                return None;
            }
            let (arg, remaining) = input.split_once(separator)?;
            if remaining.contains(separator) {
                return None;
            }
            output.push_str(arg);
            input = remaining;
            rest = remainder;
            translated = next;
        } else {
            if next.contains('{') {
                return None;
            }
            output.push_str(input.strip_suffix(tail)?);
            output.push_str(next);
            return Some(output);
        }
    }
}

#[tauri::command]
pub fn set_deck_language(
    window: WebviewWindow,
    menu: State<'_, Menu<tauri::Wry>>,
    state: State<'_, Arc<Desktop>>,
    locale: String,
) -> Result<(), ()> {
    if window.label() != "main" {
        return Err(());
    }
    let english = match locale.as_str() {
        "en-US" => true,
        "zh-CN" => false,
        _ => return Err(()),
    };
    let paused = state.job.lock().map_err(|_| ())?.paused;
    ENGLISH.store(english, Ordering::Relaxed);
    for (id, label) in TRAY {
        let item = menu.get(id).ok_or(())?;
        let label = if id == "pause" && paused {
            "恢复新任务"
        } else {
            label
        };
        item.as_menuitem()
            .ok_or(())?
            .set_text(text(label))
            .map_err(|_| ())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_labels_include_tray_items_and_destructive_actions() {
        for label in TRAY.iter().map(|(_, label)| *label).chain([
            "恢复新任务",
            "永久删除工作树",
            "确认永久清除 · 无法撤销",
            "取消",
        ]) {
            assert!(TEXT.contains_key(label), "{label}");
        }
        assert!(TEXT["确认永久清除 · 无法撤销"].contains("undone"));
    }

    #[test]
    fn data_is_not_translated_or_interpreted_as_a_template() {
        let template = "本次允许扫描 {name}？";
        let result =
            interpolate("本次允许扫描 D:\\删除\\{name}？", template, &TEXT[template]).unwrap();
        assert!(result.contains("D:\\删除\\{name}"));
        assert_eq!(line("D:\\目录\\删除"), "D:\\目录\\删除");
        assert_eq!(line("unmapped: 测试"), "unmapped: 测试");
        assert_eq!(
            interpolate("已选择 A/B/C", "已选择 {a}/{b}", "{a} {b}"),
            None
        );
    }
}
