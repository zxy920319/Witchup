//! Workspace shares the desktop analysis routes. The WebView supplies only an opaque ID.
use super::{Credential, Preference, Protocol, Saved, Use, cpu, space};
use crate::explanation::{Facts, Source};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::Path;

struct Route {
    id: String,
    label: String,
    saved: Saved,
    port: Option<u16>,
}

fn anonymous(p: Preference) -> Saved {
    Saved {
        slot: None,
        revision: 1,
        invalid: false,
        preference: Some(p),
    }
}

// The signed workspace preview has a separate data directory. Read only the
// user's existing preview catalog, never its credentials, grants or task data.
fn previous(dir: &Path) -> Vec<Saved> {
    let dir_name = dir.file_name().and_then(|v| v.to_str());
    if dir_name != Some(crate::names::WORKTREE042_ID)
        && dir_name != Some(crate::names::LEGACY_WORKTREE042_ID)
    {
        return vec![];
    }
    let Some(parent) = dir.parent() else {
        return vec![];
    };
    let preview = crate::names::preview_dir(parent);
    let _ = crate::names::migrate_app_data(&preview);
    let path = {
        let current = crate::names::db_path(&preview);
        if current.is_file() {
            current
        } else {
            crate::names::legacy_db_path(&preview)
        }
    };
    let Ok(db) =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return vec![];
    };
    let Ok(mut q)=db.prepare("SELECT preference FROM model_preferences WHERE purpose IN ('default','explain') UNION ALL SELECT preference FROM ai_catalog")else{return vec![]};
    let Ok(rows) = q.query_map([], |r| r.get::<_, String>(0)) else {
        return vec![];
    };
    rows.flatten()
        .filter_map(|s| serde_json::from_str::<Preference>(&s).ok())
        .filter(|p| matches!(p.credential, Credential::Anonymous) && p.validate().is_ok())
        .map(anonymous)
        .collect()
}
fn local_port(p: &Preference) -> Option<u16> {
    let url = url::Url::parse(&p.endpoint).ok()?;
    if url.scheme() != "http" || !matches!(url.host_str(), Some("localhost" | "127.0.0.1")) {
        return None;
    }
    match (p.protocol, url.port()) {
        (Protocol::Ollama, Some(11434)) => Some(11434),
        (Protocol::OpenAiCompatible, Some(n @ (8080 | 1234))) => Some(n),
        _ => None,
    }
}
fn add(routes: &mut Vec<Route>, source: &str, saved: Saved) {
    let Some(p) = saved.preference.as_ref() else {
        return;
    };
    if p.validate().is_err() {
        return;
    }
    let port = local_port(p);
    if routes.iter().any(|r| {
        r.saved.preference.as_ref().is_some_and(|v| {
            v.protocol == p.protocol
                && v.model == p.model
                && r.saved.slot == saved.slot
                && (v.endpoint == p.endpoint || port.is_some() && port == r.port)
        })
    }) {
        return;
    }
    let label = match p.protocol {
        Protocol::Codex => "Codex · OpenAI".to_owned(),
        Protocol::Dsh => "DeepSeek Harness · DeepSeek".to_owned(),
        Protocol::Agy => "Antigravity · Google".to_owned(),
        Protocol::Grok => "Grok · xAI".to_owned(),
        Protocol::Codebuddy => "CodeBuddy · Tencent".to_owned(),
        _ => format!(
            "{} · {} · {}",
            p.model,
            if p.protocol == Protocol::Ollama {
                "Ollama"
            } else {
                "OpenAI 兼容"
            },
            p.endpoint
        ),
    };
    let id = format!(
        "{source}:{:x}",
        Sha256::digest(serde_json::to_vec(&saved).unwrap())
    );
    routes.push(Route {
        id,
        label,
        saved,
        port,
    })
}
fn bound(dir: &Path) -> crate::Result<Vec<Route>> {
    let mut out = vec![];
    for (_, saved) in space::routes(dir)? {
        add(&mut out, "saved", saved)
    }
    let ticket = super::read(dir, Use::TicketReview)?;
    if ticket.slot.is_none() {
        add(&mut out, "saved", ticket)
    }
    for saved in previous(dir) {
        add(&mut out, "preview", saved)
    }
    add(
        &mut out,
        "builtin",
        anonymous(Preference {
            protocol: Protocol::Codex,
            endpoint: "codex://local".into(),
            model: "Codex (OpenAI)".into(),
            timeout_seconds: 90,
            credential: Credential::Anonymous,
        }),
    );
    add(
        &mut out,
        "builtin",
        anonymous(Preference {
            protocol: Protocol::Dsh,
            endpoint: "dsh://local".into(),
            model: "DeepSeek Harness (DeepSeek)".into(),
            timeout_seconds: 90,
            credential: Credential::Anonymous,
        }),
    );
    add(
        &mut out,
        "builtin",
        anonymous(Preference {
            protocol: Protocol::Agy,
            endpoint: "agy://local".into(),
            model: "Antigravity (Google)".into(),
            timeout_seconds: 90,
            credential: Credential::Anonymous,
        }),
    );
    add(
        &mut out,
        "builtin",
        anonymous(Preference {
            protocol: Protocol::Grok,
            endpoint: "grok://local".into(),
            model: "Grok (xAI)".into(),
            timeout_seconds: 90,
            credential: Credential::Anonymous,
        }),
    );
    add(
        &mut out,
        "builtin",
        anonymous(Preference {
            protocol: Protocol::Codebuddy,
            endpoint: "codebuddy://local".into(),
            model: "CodeBuddy (Tencent)".into(),
            timeout_seconds: 90,
            credential: Credential::Anonymous,
        }),
    );
    Ok(out)
}
fn discover(port: u16) -> Vec<String> {
    super::assistant::discover(port)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| {
            !s.to_ascii_lowercase().contains("embed") && !s.to_ascii_lowercase().contains("cloud")
        })
        .collect()
}
fn local(port: u16, name: String) -> Saved {
    anonymous(Preference {
        protocol: if port == 11434 {
            Protocol::Ollama
        } else {
            Protocol::OpenAiCompatible
        },
        endpoint: format!("http://127.0.0.1:{port}"),
        model: name,
        timeout_seconds: 120,
        credential: Credential::Anonymous,
    })
}
fn list(dir: &Path) -> crate::Result<(Vec<Route>, HashSet<(u16, String)>)> {
    let mut routes = bound(dir)?;
    let mut live = HashSet::new();
    std::thread::scope(|s| {
        let jobs = [11434, 1234, 8080].map(|port| (port, s.spawn(move || discover(port))));
        for (port, job) in jobs {
            for name in job.join().unwrap_or_default() {
                live.insert((port, name.clone()));
                add(&mut routes, "live", local(port, name))
            }
        }
    });
    Ok((routes, live))
}
pub fn choices(dir: &Path) -> crate::Result<Vec<Value>> {
    let (routes, live) = list(dir)?;
    let codex_ready = crate::tools::harness::codex_available().unwrap_or(false);
    let dsh_ready = crate::tools::harness::dsh_available().unwrap_or(false);
    let agy_ready = crate::tools::harness::agy_available().unwrap_or(false);
    let grok_ready = crate::tools::harness::grok_available().unwrap_or(false);
    let codebuddy_ready = crate::tools::harness::codebuddy_available().unwrap_or(false);
    Ok(routes.iter().map(|r|{
 let p=r.saved.preference.as_ref().unwrap();
 let codex=p.protocol==Protocol::Codex;
 let dsh=p.protocol==Protocol::Dsh;
 let agy=p.protocol==Protocol::Agy;
 let grok=p.protocol==Protocol::Grok;
 let codebuddy=p.protocol==Protocol::Codebuddy;
 let status=if codex{if codex_ready{"使用 Codex 登录，确认后发送给 OpenAI"}else{"请检查 Codex 安装及登录，确认后发送给 OpenAI"}}else if dsh{if dsh_ready{"使用 DeepSeek Harness 登录，确认后发送给 DeepSeek"}else{"请检查 DeepSeek Harness 安装，确认后发送给 DeepSeek"}}else if agy{if agy_ready{"使用 Antigravity 登录，确认后发送给 Google"}else{"请检查 Antigravity 安装，确认后发送给 Google"}}else if grok{if grok_ready{"使用 Grok 登录，确认后发送给 xAI"}else{"请检查 Grok 安装，确认后发送给 xAI"}}else if codebuddy{if codebuddy_ready{"使用本机 CodeBuddy 登录，确认后发送给腾讯"}else{"请检查 CodeBuddy 安装及登录，确认后发送给腾讯"}}else if let Some(port)=r.port{
 if live.contains(&(port,p.model.clone())){"本机已检测到模型"}else{"已保存，当前未检测到模型，请检查服务"}
 }else{"已配置，发送前请核对服务地址"};
 json!({"id":r.id,"label":r.label,"status":status,"name":p.model,"ollama":r.port==Some(11434)})
 }).collect())
}
pub(crate) fn analyze(
    dir: &Path,
    choice: Option<&str>,
    prompt: String,
    count: usize,
    active: &impl Fn() -> bool,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<Value, String> {
    let mut routes = bound(dir).map_err(|_| "无法读取 AI 设置")?;
    // Compatibility for the local-only test/API helper. The desktop always supplies an ID.
    let local_only = choice.is_none();
    if local_only || choice.is_some_and(|id| id.starts_with("live:")) {
        let ports: &[u16] = if local_only {
            &[11434]
        } else {
            &[11434, 1234, 8080]
        };
        for &port in ports {
            for name in discover(port) {
                add(&mut routes, "live", local(port, name))
            }
        }
    }
    let route = routes
        .into_iter()
        .find(|r| {
            choice.map_or(r.port == Some(11434) && r.saved.slot.is_none(), |id| {
                r.id == id
            })
        })
        .ok_or("模型已变化，请刷新后重新选择")?;
    let id = route.id;
    let resolve = || -> crate::Result<(u32, Saved)> {
        if id.starts_with("live:") {
            let p = route.saved.preference.as_ref().unwrap();
            return Ok((0, local(route.port.unwrap(), p.model.clone())));
        }
        let saved = bound(dir)?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or("模型设置已变化")?
            .saved;
        Ok((0, saved))
    };
    let subject = cpu::Subject {
        source: Source::Vault,
        target: Sha256::digest(prompt.as_bytes())[..16].try_into().unwrap(),
        facts: Facts::SpaceItem {
            files: count as u64,
            bytes: 0,
            folder: true,
        },
        label: "Workspace",
        question: "分析所选目录的用途及保留风险",
        prompt,
    };
    let answer = cpu::reviewed(dir, 1, subject, resolve, active, |preview| {
        confirm(&format!(
            "{}\n只发送下方摘要，不发送文件正文。分析不会执行删除。\n{preview}",
            route.label
        ))
    })
    .map_err(|e| match e {
        "denied" => "已取消分析",
        "changed" | "settings" | "route" => "确认已过期或 AI 配置发生变化，请刷新重试",
        "credential" => "所选服务的凭据不可用，请检查 AI 设置",
        "login" => "命令行账号验证失败，请重新登录后再试",
        "length" => "输入超出命令行限制，请缩小分析范围",
        "offline" => "无法连接模型服务，请检查网络后重试",
        "timeout" => "模型响应超时，请稍后重试",
        "provider" => "所选 AI 暂不可用，请检查登录、服务或模型。未切换其他模型",
        _ => "模型未返回完整的结构化建议，请重试",
    })?;
    Ok(json!({"model":route.label,"answer":answer}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn preview_catalog_is_read_only_and_never_imports_slots() -> crate::Result<()> {
        let base = tempfile::tempdir()?;
        let preview = base.path().join("app.wumode.desktop.preview");
        let dir = base.path().join("app.wumode.desktop.worktree042");
        std::fs::create_dir(&preview)?;
        std::fs::create_dir(&dir)?;
        super::super::update(
            &preview,
            Use::Default,
            0,
            local(8080, "qwen".into()).preference,
        )?;
        let mut secret = local(1234, "private".into()).preference.unwrap();
        secret.credential = Credential::ProtectedSlot;
        super::super::update(&preview, Use::Explain, 0, Some(secret))?;
        let routes = bound(&dir)?;
        assert_eq!(routes.iter().filter(|r| r.port == Some(8080)).count(), 1);
        assert!(!routes.iter().any(|r| r.port == Some(1234)));
        assert!(super::super::catalog(&dir, None)?.is_empty());
        assert!(super::super::read(&dir, Use::Default)?.preference.is_none());
        let id = routes
            .iter()
            .find(|r| r.port == Some(8080))
            .unwrap()
            .id
            .clone();
        super::super::update(&preview, Use::Default, 1, None)?;
        assert!(
            analyze(&dir, Some(&id), "mock".into(), 1, &|| true, |_| panic!(
                "stale choice"
            ))
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn codex_approval_names_openai_and_cancel_sends_nothing() -> crate::Result<()> {
        let dir = tempfile::tempdir()?;
        let route = bound(dir.path())?
            .into_iter()
            .find(|r| r.label.contains("Codex"))
            .unwrap();
        let mut seen = false;
        let r = analyze(
            dir.path(),
            Some(&route.id),
            "sample only".into(),
            1,
            &|| true,
            |p| {
                seen = p.contains("OpenAI") && p.contains("sample only");
                false
            },
        );
        assert!(seen && r.unwrap_err().contains("取消"));
        Ok(())
    }
    #[test]
    fn compatible_server_receives_only_reviewed_request() -> crate::Result<()> {
        let dir = tempfile::tempdir()?;
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let p = Preference {
            endpoint: format!("http://{}", listener.local_addr()?),
            protocol: Protocol::OpenAiCompatible,
            model: "demo".into(),
            credential: Credential::Anonymous,
            timeout_seconds: 6,
        };
        super::super::update(dir.path(), Use::Explain, 0, Some(p))?;
        let id = bound(dir.path())?.remove(0).id;
        let server = std::thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut buffer = vec![];
            let mut chunk = [0; 4096];
            loop {
                let n = client.read(&mut chunk).unwrap();
                assert!(n > 0);
                buffer.extend_from_slice(&chunk[..n]);
                if let Some(i) = buffer.windows(4).position(|w| w == b"\r\n\r\n")
                    && serde_json::from_slice::<Value>(&buffer[i + 4..]).is_ok()
                {
                    break;
                }
            }
            let content =
                json!({"decision":"demo","evidence":"test","limits":"none","next":"wait"})
                    .to_string();
            let body = json!({"choices":[{"message":{"content":content}}]}).to_string();
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
            String::from_utf8(buffer).unwrap()
        });
        let mut reviewed = String::new();
        let out = analyze(
            dir.path(),
            Some(&id),
            "mock-data".into(),
            1,
            &|| true,
            |p| {
                reviewed = p.to_owned();
                true
            },
        )?;
        let sent = server.join().unwrap();
        assert!(sent.starts_with("POST /v1/chat/completions "));
        assert!(reviewed.contains(sent.split_once("\r\n\r\n").unwrap().1));
        assert_eq!(out["answer"]["decision"], "demo");
        Ok(())
    }
}
