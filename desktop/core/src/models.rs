//! Model hints use only the authorized relative name and logical length.
//! Neither a model identity nor a tensor dtype can be proven by a filename.
pub mod catalog;
pub mod graph;
pub(crate) mod https;
pub mod publishers;
pub mod review;
use regex::Regex;
use std::{path::Path, sync::LazyLock};
const MIB: u64 = 1024 * 1024;
pub(crate) fn category(path: &Path, bytes: u64, fallback: &'static str) -> &'static str {
    if fallback == "protected" {
        return fallback;
    }
    let leaf = path
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or_default();
    if leaf.ends_with(".witchup-vault-disabled") || leaf.ends_with(".disksense-disabled") {
        return "model_disabled";
    }
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "downloadinprogress" | "incomplete" | "part" | "crdownload" => "model_partial",
        "gguf" | "safetensors" | "ckpt" | "onnx" | "pth" | "pt" | "ggml" | "sft" => "model",
        "bin" if bytes >= 10 * MIB => "model",
        _ if bytes > MIB
            && path
                .parent()
                .is_some_and(|p| p.iter().any(|c| c == "blobs")) =>
        {
            "model_blob"
        }
        _ => fallback,
    }
}
pub(crate) fn precision(path: &str, category: &str) -> Option<String> {
    if !matches!(
        category,
        "model" | "model_partial" | "model_disabled" | "model_blob"
    ) {
        return None;
    }
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?:^|[-._])(?<label>q[2-8](?:_k_[lsm]|_[01])?|iq\d\w*|nvfp4|w4a8|bf16|f16|fp(?:16|32|4|8)|int[48])(?:$|[-._])"
    ).expect("static precision grammar")
    });
    let stem = Path::new(path).file_stem()?.to_str()?.to_ascii_lowercase();
    LABEL.captures(&stem).map(|c| c["label"].to_owned())
}
#[test]
fn name_hint_has_boundaries_and_no_content_access() {
    assert_eq!(precision("q5_k_s.gguf", "model").as_deref(), Some("q5_k_s"));
    assert_eq!(precision("Q7.F16.pt", "model").as_deref(), Some("q7"));
    assert_eq!(precision("xFP16.onnx", "model"), None);
    assert_eq!(precision("x-FP16.txt", "other"), None);
    assert_eq!(category(Path::new("x.bin"), 10 * MIB - 1, "other"), "other");
    assert_eq!(
        category(Path::new("blobs/x.sqlite"), 20 * MIB, "protected"),
        "protected"
    );
}
