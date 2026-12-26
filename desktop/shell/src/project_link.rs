//! Optional Deck entry point for the CLI's manual project link flow.
use super::*;
use wumode_core::tools::bridge::workspace::{Report, Target};
use wumode_core::{skill_roots, tools::onboarding};

fn available(window: &tauri::WebviewWindow) -> bool {
    window.label() == "main" && window.is_visible().unwrap_or(false) && product_enabled()
}

#[tauri::command]
pub async fn workspace_access(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    target: Target,
) -> Result<Report, &'static str> {
    if !available(&window) {
        return Err("unavailable");
    }
    let d = state.inner().clone();
    let probe = {
        let mut job = d.job.lock().map_err(|_| "unavailable")?;
        if job.quitting || job.paused {
            return Err("unavailable");
        }
        job.workspace_access.begin(target).ok_or("invalid_target")?
    };
    let result = tauri::async_runtime::spawn_blocking(move || probe.run())
        .await
        .map_err(|_| "unavailable")?;
    if !available(&window) {
        return Err("unavailable");
    }
    let mut job = d.job.lock().map_err(|_| "unavailable")?;
    if job.quitting || job.paused {
        return Err("unavailable");
    }
    job.workspace_access.finish(result).ok_or("stale_target")
}

use onboarding::{Binding, Project};

#[derive(Default)]
pub(super) struct Catalog {
    revision: u64,
    projects: Vec<Project>,
    selected: Option<Project>,
    folder: Option<Folder>,
}

#[derive(Clone, Serialize)]
pub struct Folder {
    #[serde(skip)]
    scope: Vec<u8>,
    path: String,
    binding: Option<Binding>,
}

#[derive(Serialize)]
pub struct View {
    revision: u64,
    projects: Vec<Project>,
    selected: Option<Project>,
    folder: Option<Folder>,
}

impl Catalog {
    pub(super) fn known_hub(&self, origin: &str) -> bool {
        self.projects.iter().any(|r| r.origin == origin)
            || self.selected.as_ref().is_some_and(|r| r.origin == origin)
    }
    fn get(&self, revision: u64, index: usize) -> onboarding::Result<Project> {
        if self.revision != revision {
            return Err("changed");
        }
        self.projects.get(index).cloned().ok_or("changed")
    }
    fn publish(&mut self) -> View {
        self.revision += 1;
        View {
            revision: self.revision,
            projects: self.projects.clone(),
            selected: self.selected.clone(),
            folder: self.folder.clone(),
        }
    }
}
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    List,
    Select {
        revision: u64,
        index: usize,
    },
    Sync {
        revision: u64,
        index: usize,
    },
    Folder,
    Bind {
        revision: u64,
        index: usize,
        unlink: bool,
    },
}

fn ready(d: &Desktop, w: &tauri::WebviewWindow) -> onboarding::Result<()> {
    if !available(w) {
        return Err("unavailable");
    }
    let j = d.job.lock().map_err(|_| "unavailable")?;
    if j.paused || j.quitting {
        Err("unavailable")
    } else {
        Ok(())
    }
}

#[tauri::command]
pub async fn hub_projects(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: Request,
) -> onboarding::Result<View> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || execute(d, window, request))
        .await
        .map_err(|_| "unavailable")?
}

fn execute(
    d: Arc<Desktop>,
    window: tauri::WebviewWindow,
    request: Request,
) -> onboarding::Result<View> {
    let _lock = d.candidates.try_lock().map_err(|_| "busy")?;
    ready(&d, &window)?;
    let thread = onboarding::thread()?;
    let get = |revision, index| {
        d.job
            .lock()
            .map_err(|_| "unavailable")?
            .project_catalog
            .get(revision, index)
    };
    match request {
        Request::List | Request::Sync { .. } => {
            let (previous, cached, folder) = {
                let j = d.job.lock().map_err(|_| "unavailable")?;
                (
                    j.project_catalog.selected.clone(),
                    j.project_catalog.projects.clone(),
                    j.project_catalog.folder.clone(),
                )
            };
            let syncing = if let Request::Sync { revision, index } = request {
                let source = get(revision, index)?;
                if !previous.as_ref().is_some_and(|p| source.same(p)) {
                    return Err("changed");
                }
                source.verify(&thread, true)?;
                Some(source)
            } else {
                None
            };
            let mut projects = match onboarding::list(&thread) {
                Ok(rows) => rows,
                Err("unconfigured") => {
                    // A missing Client profile is not proof of an empty Hub.
                    let linked = wumode_core::model_settings::assistant::projects::read(
                        &d.dir,
                        Default::default(),
                        None,
                        None,
                    )
                    .map_err(|_| "unconfigured")?;
                    if linked["state"] == "listed"
                        && linked["projects"].as_array().is_some_and(Vec::is_empty)
                    {
                        return Err("empty");
                    }
                    return Err("unconfigured");
                }
                Err(e) => return Err(e),
            };
            if let Some(source) = syncing.as_ref() {
                let verified = projects.iter().find(|p| source.same(p)).ok_or("changed")?;
                if verified.access_pending || !verified.business_access {
                    return Err("pending");
                }
            }

            let mut selected = previous.clone();
            if let Some(row) = projects
                .iter_mut()
                .find(|p| previous.as_ref().is_some_and(|old| old.same(p)))
            {
                row.name = Some(row.verify(&thread, false)?);
                selected = Some(row.clone());
            } else if previous.is_none() && projects.len() == 1 {
                let p = &mut projects[0];
                p.name = Some(p.verify(&thread, false)?);
                selected = Some(p.clone())
            }
            // Labels are only hints. Recheck the selected route before use.
            for p in projects.iter_mut().filter(|p| p.name.is_none()) {
                p.name = cached
                    .iter()
                    .find(|old| old.same(p))
                    .and_then(|old| old.name.clone());
            }
            for chunk in projects.chunks_mut(4) {
                ready(&d, &window)?;
                std::thread::scope(|scope| {
                    for p in chunk.iter_mut().filter(|p| p.name.is_none()) {
                        scope.spawn(|| {
                            p.name = p.label(&thread).ok();
                        });
                    }
                });
            }
            // A stale local binding must not come back after a failed write or a replaced directory.
            let folder = folder.and_then(|mut folder| {
                let path = std::path::Path::new(&folder.path);
                let grant = skill_roots::grant(&d.dir, path, false).ok()?;
                if grant.scope().ok()? != folder.scope {
                    return None;
                }
                folder.binding = onboarding::binding(&thread, path).ok()?;
                Some(folder)
            });
            ready(&d, &window)?;
            let mut j = d.job.lock().map_err(|_| "unavailable")?;
            j.project_catalog.folder = folder;
            j.project_catalog.projects = projects;
            j.project_catalog.selected = selected;
            Ok(j.project_catalog.publish())
        }
        Request::Select { revision, index } => {
            let mut p = get(revision, index)?;
            p.name = Some(p.verify(&thread, false)?);
            ready(&d, &window)?;
            let mut j = d.job.lock().map_err(|_| "unavailable")?;
            j.project_catalog.get(revision, index)?;
            j.workspace_access.invalidate();
            j.project_catalog.projects[index] = p.clone();
            j.project_catalog.selected = Some(p);
            Ok(j.project_catalog.publish())
        }
        Request::Folder => {
            let path = rfd::FileDialog::new()
                .set_parent(&window)
                .set_title(crate::language::text("选择要管理绑定的本机目录"))
                .pick_folder()
                .ok_or("cancelled")?;
            ready(&d, &window)?;
            let grant = skill_roots::grant(&d.dir, &path, false).map_err(|_| "directory")?;
            let scope = grant.scope().map_err(|_| "directory")?;
            let label = path
                .to_str()
                .filter(|s| {
                    !s.chars().any(|c| {
                        c.is_control()
                            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
                })
                .ok_or("directory")?;
            let binding = onboarding::binding(&thread, &path)?;
            ready(&d, &window)?;
            let mut j = d.job.lock().map_err(|_| "unavailable")?;
            j.project_catalog.folder = Some(Folder {
                scope,
                path: label.to_owned(),
                binding,
            });
            Ok(j.project_catalog.publish())
        }
        Request::Bind {
            revision,
            index,
            unlink,
        } => {
            let p = get(revision, index)?;
            let folder = d
                .job
                .lock()
                .map_err(|_| "unavailable")?
                .project_catalog
                .folder
                .clone()
                .ok_or("directory")?;
            let name = p.verify(&thread, false)?;
            let path = std::path::Path::new(&folder.path);
            let grant = skill_roots::grant(&d.dir, path, false).map_err(|_| "directory")?;
            if grant.scope().map_err(|_| "directory")? != folder.scope {
                return Err("directory");
            }
            let action = if unlink {
                "解除绑定"
            } else if folder.binding.is_some() {
                "更改绑定"
            } else {
                "绑定目录"
            };
            let old = folder
                .binding
                .as_ref()
                .map(|b| b.project_id.as_str())
                .unwrap_or("未绑定");
            let text = format!(
                "{action}？\n{}\n原绑定　{old}\n项目　{name} · {}\n{}\n只修改本机目录绑定，不改变 Hub 授权或 Git 远程仓库。",
                folder.path, p.project_id, p.origin
            );
            ready(&d, &window)?;
            if !cleanup::confirm_action(&window, &text, "确认项目目录变更")
            {
                return Err("cancelled");
            }
            ready(&d, &window)?;
            get(revision, index)?;
            let binding = p.apply(&thread, path, folder.binding.as_ref(), unlink)?;
            let mut j = d.job.lock().map_err(|_| "unavailable")?;
            j.workspace_access.invalidate();
            j.project_catalog.folder = Some(Folder { binding, ..folder });
            Ok(j.project_catalog.publish())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_rejects_stale_choices_and_untrusted_hub() {
        let mut c = Catalog::default();
        c.projects.push(Project {
            project_id: "project".into(),
            workspace_id: "workspace".into(),
            device_id: "device".into(),
            origin: "https://hub.example".into(),
            use_device_flag: true,
            business_access: true,
            access_pending: false,
            name: None,
        });
        let rev = c.publish().revision;
        assert!(c.known_hub("https://hub.example"));
        assert!(!c.known_hub("https://other.example"));
        assert!(c.get(rev, 0).is_ok());
        assert_eq!(c.get(rev, 1), Err("changed"));
        c.publish();
        assert_eq!(c.get(rev, 0), Err("changed"));
    }
    #[test]
    fn webview_cannot_supply_a_path_or_route() {
        for field in ["path", "project_id", "origin", "args"] {
            let mut v = serde_json::json!({"kind":"bind","revision":1,"index":0,"unlink":false});
            assert!(serde_json::from_value::<Request>(v.clone()).is_ok());
            v[field] = "injected".into();
            assert!(serde_json::from_value::<Request>(v).is_err());
        }
    }
}
