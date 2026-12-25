//! Disposable child for the opt-in WebView recovery test.
#[path = "../tests/support/truncated.rs"]
mod truncated;

fn main() -> wumode_core::Result<()> {
    if wumode_core::names::env_var_os("WUMODE_ISOLATED", "WITCHUP_ISOLATED").is_none() {
        return Err("isolated test child only".into());
    }
    truncated::broken_worker()
}
