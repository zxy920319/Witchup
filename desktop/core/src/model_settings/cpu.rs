//! A single reviewed CPU summary. The page supplies only the subscription ID.
//! All local scopes below refer to the current desktop profile, never a Hub grant.
#[cfg(test)]
mod tests;
use super::{Credential, Preference, Protocol, Use, effective};
use crate::{
    explanation::{
        Assessment, Authentication, Destination, Explanation, Facts, ModelRoute, Purpose,
        Selection, Source,
    },
    monitor::Reading,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(super) fn slot(purpose: Use, revision: u32, p: Option<&Preference>) -> Option<String> {
    let p = p?;
    if matches!(p.credential, Credential::Anonymous) {
        return None;
    }
    let digest = Sha256::digest(serde_json::to_vec(p).ok()?);
    Some(format!("Witchup/{}/{revision}/{digest:x}", purpose.key()))
}
fn id(data: impl AsRef<[u8]>) -> [u8; 16] {
    Sha256::digest(data)[..16].try_into().unwrap()
}
fn summary(rows: &[Reading], generation: u64) -> Option<Facts> {
    let first = rows.first()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    if now.checked_sub(first.at_ms)? >= first.ttl_ms {
        return None;
    }
    let mut values = Vec::new();
    for r in rows.iter().take(30) {
        if r.generation != generation || r.device != "local" || r.source != "Win32" {
            return None;
        }
        if let Some(v) = r.cpu_percent {
            values.push(v)
        }
    }
    let latest = first.cpu_percent?;
    if values.len() < 3 {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    Some(Facts::Cpu {
        samples: values.len() as u32,
        latest,
        median: (values[mid] + values[(values.len() - 1) / 2]) / 2.,
        peak: *values.last()?,
    })
}
const QUESTION: &str = "解释本机 CPU 使用率变化与风险。仅返回中文 JSON，decision、evidence、limits、next 各为不超过 500 字的字符串。";
fn payload(p: &Preference, prompt: String) -> Option<(url::Url, String)> {
    let mut url = url::Url::parse(&p.endpoint).ok()?;
    if url.scheme() == "http" {
        if matches!(p.credential, Credential::ProtectedSlot) {
            return None;
        }
        if url.host_str() == Some("localhost") {
            url.set_host(Some("127.0.0.1")).ok()?
        }
        if url.host_str() != Some("127.0.0.1") {
            return None;
        }
    }
    let path = match (p.protocol, url.path().trim_end_matches('/')) {
        (Protocol::Codex, _) => "",
        (Protocol::Ollama, "" | "/api") => "/api/chat",
        (Protocol::OpenAiCompatible, "" | "/v1") => "/v1/chat/completions",
        _ => return None,
    };
    url.set_path(path);
    if p.protocol == Protocol::Codex {
        return Some((url, prompt));
    }
    let mut body =
        json!({"model":p.model,"stream":false,"messages":[{"role":"user","content":prompt}]});
    if p.protocol == Protocol::Ollama {
        body["format"] = json!("json")
    }
    Some((url, body.to_string()))
}
fn decode(protocol: Protocol, bytes: &[u8]) -> Option<Assessment> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let path = match protocol {
        Protocol::Codex => return None,
        Protocol::Ollama => "/message/content",
        Protocol::OpenAiCompatible => "/choices/0/message/content",
    };
    serde_json::from_str(value.pointer(path)?.as_str()?).ok()
}

pub fn explain(
    dir: &Path,
    generation: u64,
    rows: &[Reading],
    active: impl Fn() -> bool,
    review: impl FnOnce(&str) -> bool,
) -> Result<Assessment, &'static str> {
    let facts = summary(rows, generation).ok_or("samples")?;
    let Facts::Cpu {
        samples,
        latest,
        median,
        peak,
    } = facts
    else {
        return Err("samples");
    };
    let prompt = format!(
        "{QUESTION} 样本数 {samples}，最新 {latest:.1}%，中位数 {median:.1}%，峰值 {peak:.1}%。"
    );
    reviewed(
        dir,
        generation,
        Subject {
            source: Source::Home,
            target: id("local/Win32/cpu"),
            facts,
            label: "本机 CPU",
            question: QUESTION,
            prompt,
        },
        || effective(dir, Use::Explain),
        active,
        review,
    )
}
pub(super) struct Subject {
    pub source: Source,
    pub target: [u8; 16],
    pub facts: Facts,
    pub label: &'static str,
    pub question: &'static str,
    pub prompt: String,
}
pub(super) fn reviewed(
    dir: &Path,
    generation: u64,
    subject: Subject,
    resolve: impl Fn() -> crate::Result<(u32, super::Saved)>,
    active: impl Fn() -> bool,
    review: impl FnOnce(&str) -> bool,
) -> Result<Assessment, &'static str> {
    let Subject {
        source,
        target,
        facts,
        label,
        question,
        prompt,
    } = subject;
    let (override_revision, saved) = resolve().map_err(|_| "settings")?;
    if saved.invalid {
        return Err("route");
    }
    let p = saved.preference.ok_or("settings")?;
    let (url, body) = payload(&p, prompt).ok_or("route")?;
    let endpoint = id(url.as_str());
    let scope = id(dir.as_os_str().as_encoded_bytes());
    let stamp = serde_json::to_vec(&p).map_err(|_| "settings")?;
    let key = Selection {
        source,
        device: scope,
        project: id(if source == Source::Home {
            "desktop-local-monitor"
        } else {
            "desktop-inventory"
        }),
        target,
        repository: None,
        provider: id(&stamp),
        grant: id(generation.to_le_bytes()),
        route: ModelRoute {
            endpoint,
            model: id(&p.model),
            protocol: p.protocol,
            purpose: Purpose::Explain,
            authentication: saved
                .slot
                .as_ref()
                .map_or(Authentication::NoKeyRequired, |s| {
                    Authentication::ProtectedReference(id(s))
                }),
            destination: Destination::External(endpoint),
            approved_external: Some(endpoint),
            revision: saved.revision.into(),
        },
    };
    let now = Instant::now();
    let until = now + Duration::from_secs(60);
    let session = Explanation::select(key, facts, now, until).map_err(|_| "samples")?;
    let valid = || {
        active()
            && resolve().ok().is_some_and(|(rev, s)| {
                rev == override_revision
                    && s.slot == saved.slot
                    && s.revision == saved.revision
                    && s.preference
                        .as_ref()
                        .and_then(|v| serde_json::to_vec(v).ok())
                        .as_ref()
                        == Some(&stamp)
            })
            && active()
            && Instant::now() < until
    };
    let mode = saved.slot.as_deref().unwrap_or("匿名");
    let preview = if p.protocol == Protocol::Codex {
        format!("使用本机 Codex 登录，将以下{label}摘要发送至 OpenAI。仅本次有效。\n\n{body}")
    } else {
        format!(
            "{label} · 记录 {generation} · 配置版本 {} · 本次有效 60 秒\nPOST {url}\n凭据：{mode}\n\n{body}\n\n请核实此服务是最终处理方。若存在代理转发或去向不明，请取消。确定仅允许本次发送。",
            saved.revision
        )
    };
    let failure = Cell::new("changed");
    session
        .ask_reviewed(
            question,
            || valid().then_some(key),
            |_, _, _| {
                let yes = review(&preview);
                if !yes {
                    failure.set("denied")
                }
                yes
            },
            |_| {
                failure.set("provider");
                let timeout = Duration::from_secs(p.timeout_seconds.into())
                    .min(until.saturating_duration_since(Instant::now()));
                if timeout.as_millis() == 0 {
                    return Err("expired".into());
                }
                if p.protocol == Protocol::Codex {
                    let text = crate::tools::harness::codex_json(&body, valid)?;
                    failure.set("invalid");
                    return Ok(serde_json::from_str::<Assessment>(&text)?);
                }
                let bytes = crate::model_http::send(
                    &url,
                    timeout,
                    valid,
                    Some(body.as_bytes()),
                    saved.slot.as_deref(),
                )
                .inspect_err(|e| {
                    if e.raw_os_error() == Some(1168)
                        || e.kind() == std::io::ErrorKind::InvalidInput
                    {
                        failure.set("credential")
                    }
                })?;
                failure.set("invalid");
                let answer = decode(p.protocol, &bytes).ok_or("invalid")?;
                Ok(answer)
            },
        )
        .map_err(|_| if !valid() { "changed" } else { failure.get() })
}
