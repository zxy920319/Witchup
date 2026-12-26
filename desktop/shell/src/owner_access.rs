//! Open the signed-in owner's access page. Never accept a path, challenge,
//! callback or browser credential from the webview.
use super::{Desktop, overview, product_enabled};
use std::sync::Arc;
use tauri::{State, Url, WebviewWindow};

fn owner_url(origin: &str) -> Option<String> {
    let mut url = Url::parse(origin).ok()?;
    if url.scheme() != "https" || !url.has_host() || url.origin().ascii_serialization() != origin {
        return None;
    }
    url.set_path("/owner/");
    Some(url.into())
}

#[tauri::command]
pub fn open_workspace_access(
    state: State<'_, Arc<Desktop>>,
    window: WebviewWindow,
    origin: String,
) -> Result<(), ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) || !product_enabled() {
        return Err(());
    }
    let url = owner_url(&origin).ok_or(())?;
    let job = state.job.lock().map_err(|_| ())?;
    if job.quitting || !job.project_catalog.known_hub(&origin) {
        return Err(());
    }
    drop(job);
    overview::open_verified(&url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_canonical_https_origin_can_open_the_fixed_owner_page() {
        assert_eq!(
            owner_url("https://hub.example:9443").as_deref(),
            Some("https://hub.example:9443/owner/")
        );
        for value in [
            "http://hub.example",
            "https://hub.example/owner/#connect=abc",
            "https://hub.example?project=x",
            "https://user@hub.example",
            "https://hub.example\\other",
            "file:///C:/",
            "https://hub.example\0",
        ] {
            assert_eq!(owner_url(value), None);
        }
    }
}
