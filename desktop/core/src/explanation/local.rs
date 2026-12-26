//! Purpose-bound, anonymous local explanation. No task or harness credentials.
use super::*;
pub mod ticket;
use crate::{resident::request, store};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Ollama,
    Compatible,
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub protocol: Protocol,
    pub port: u16,
}
impl Endpoint {
    fn addr(self) -> Result<SocketAddr> {
        if !matches!(
            (self.protocol, self.port),
            (Protocol::Ollama, 11434) | (Protocol::Compatible, 1234 | 11434 | 8080)
        ) {
            return Err("unknown local service".into());
        }
        Ok(([127, 0, 0, 1], self.port).into())
    }
    pub fn models(self) -> Result<Vec<Model>> {
        self.list(self.addr()?)
    }
    fn list(self, addr: SocketAddr) -> Result<Vec<Model>> {
        let native = self.protocol == Protocol::Ollama;
        let route = if native {
            "GET /api/tags"
        } else {
            "GET /v1/models"
        };
        let raw = request(addr, route, "", Duration::from_secs(5))?;
        crate::unique::check(&raw).map_err(|_| "ambiguous list")?;
        let data: Value = serde_json::from_slice(&raw)?;
        let records = data[if native { "models" } else { "data" }]
            .as_array()
            .ok_or("missing list")?;
        let mut list = Vec::new();
        if records.len() > 512 {
            return Err("too many models".into());
        }
        for row in records {
            let Some(name) = row[if native { "name" } else { "id" }].as_str() else {
                continue;
            };
            if row.get("remote_host").is_some()
                || row.get("remote_model").is_some()
                || !valid_name(name)
            {
                continue;
            }
            let model = Model {
                name: name.into(),
                identity: if native {
                    row["digest"].as_str().ok_or("missing identity")?.to_owned()
                } else {
                    row["created"].as_u64().unwrap_or_default().to_string()
                },
            };
            if model.identity.is_empty()
                || model.identity.len() > 128
                || list.iter().any(|m: &Model| m.name == name)
            {
                return Err("ambiguous identity".into());
            }
            list.push(model)
        }
        Ok(list)
    }
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.to_ascii_lowercase().contains("cloud")
        && !name.contains("..")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/:._-".contains(&c))
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Model {
    pub name: String,
    identity: String,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub endpoint: Endpoint,
    pub model: Model,
    pub timeout: u64,
}
fn db(dir: &Path) -> Result<rusqlite::Connection> {
    let c = store::control(dir)?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS explanation_setting(id INTEGER PRIMARY KEY CHECK(id=1),sealed BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS review_setting(id INTEGER PRIMARY KEY CHECK(id=1),sealed BLOB NOT NULL)")?;
    Ok(c)
}
#[derive(Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    #[default]
    Inventory,
    Review,
}
impl Purpose {
    fn entropy(self) -> [u8; 32] {
        match self {
            Self::Inventory => Sha256::digest(b"witchup.explanation.vault.1").into(),
            Self::Review => Sha256::digest(b"witchup.explanation.review.1").into(),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Inventory => "盘点解释",
            Self::Review => "本机工单审核",
        }
    }
}
pub fn settings(dir: &Path) -> Result<Option<Settings>> {
    settings_for(dir, Purpose::Inventory)
}
pub fn settings_for(dir: &Path, purpose: Purpose) -> Result<Option<Settings>> {
    let Some(raw) = db(dir)?
        .query_row(
            match purpose {
                Purpose::Inventory => "SELECT sealed FROM explanation_setting WHERE id=1",
                Purpose::Review => "SELECT sealed FROM review_setting WHERE id=1",
            },
            [],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let setting: Settings = serde_json::from_slice(&crate::coordinator::local_data(
        purpose.entropy(),
        &raw,
        false,
    )?)?;
    setting.validate()?;
    Ok(Some(setting))
}
impl Settings {
    pub(crate) fn local_json(
        &self,
        messages: Vec<Value>,
        valid: impl Fn() -> bool,
    ) -> Result<String> {
        self.validate()?;
        self.chat(self.endpoint.addr()?, messages, valid)
    }
    fn validate(&self) -> Result<()> {
        self.endpoint.addr()?;
        if !(5..=120).contains(&self.timeout) || !valid_name(&self.model.name) {
            return Err("invalid provider".into());
        }
        Ok(())
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        self.save_for(dir, Purpose::Inventory)
    }
    pub fn save_for(&self, dir: &Path, purpose: Purpose) -> Result<()> {
        self.validate()?;
        let bytes =
            crate::coordinator::local_data(purpose.entropy(), &serde_json::to_vec(self)?, true)?;
        db(dir)?.execute(
            match purpose {
                Purpose::Inventory => "INSERT OR REPLACE INTO explanation_setting VALUES(1,?)",
                Purpose::Review => "INSERT OR REPLACE INTO review_setting VALUES(1,?)",
            },
            [bytes],
        )?;
        Ok(())
    }
    fn infer(
        &self,
        addr: SocketAddr,
        input: Input<'_>,
        valid: impl Fn() -> bool,
    ) -> Result<Assessment> {
        let mut messages = vec![
            json!({"role":"system","content":"仅解释这一次磁盘盘点的统计。用中文回答，只输出 JSON 对象，四个非空字符串各最多 500 字符，decision 是否需要处理，evidence 数据依据，limits 未知与限制，next 下一步。不可执行操作、声称已操作、推断未提供的路径或文件内容。"}),
            json!({"role":"user","content":serde_json::to_string(&input.facts)?}),
        ];
        for item in input.history {
            messages.push(json!({"role":"user","content":item.question}));
            messages
                .push(json!({"role":"assistant","content":serde_json::to_string(&item.answer)?}));
        }
        messages.push(json!({"role":"user","content":input.question}));
        let reply: Assessment = serde_json::from_str(&self.chat(addr, messages, valid)?)?;
        if !reply.valid() {
            return Err("invalid fields".into());
        }
        Ok(reply)
    }
    fn chat(
        &self,
        addr: SocketAddr,
        messages: Vec<Value>,
        valid: impl Fn() -> bool,
    ) -> Result<String> {
        let _inference = crate::resident::INFERENCE
            .try_read()
            .map_err(|_| "model release in progress")?;
        if !valid() || !self.endpoint.list(addr)?.contains(&self.model) || !valid() {
            return Err("missing model".into());
        }
        let native = self.endpoint.protocol == Protocol::Ollama;
        let mut body = json!({"model":self.model.name,"stream":false,"messages":messages});
        let route = if native {
            body["format"] = json!("json");
            body["options"] = json!({"num_predict":2048});
            "POST /api/chat"
        } else {
            body["response_format"] = json!({"type":"json_object"});
            body["max_tokens"] = json!(2048);
            "POST /v1/chat/completions"
        };
        if !valid() {
            return Err("revoked".into());
        }
        let raw = request(
            addr,
            route,
            &body.to_string(),
            Duration::from_secs(self.timeout),
        )?;
        crate::unique::check(&raw).map_err(|_| "ambiguous reply")?;
        let result: Value = serde_json::from_slice(&raw)?;
        if result.get("error").is_some()
            || !valid()
            || result["model"].as_str() != Some(&self.model.name)
        {
            return Err("unavailable".into());
        }
        let message = if native {
            if result["done"] != true || result["done_reason"] == "length" {
                return Err("incomplete".into());
            }
            &result["message"]
        } else {
            if result["choices"].as_array().is_none_or(|v| v.len() != 1)
                || result["choices"][0]["finish_reason"] != "stop"
            {
                return Err("invalid choice".into());
            }
            &result["choices"][0]["message"]
        };
        if message["role"] != "assistant"
            || !message["tool_calls"].is_null()
            || !message["function_call"].is_null()
        {
            return Err("invalid response".into());
        }
        let content = message["content"].as_str().ok_or("missing text")?;
        crate::unique::check(content.as_bytes()).map_err(|_| "ambiguous answer")?;
        Ok(content.to_owned())
    }
}
fn tag(bytes: &[u8]) -> Id {
    Sha256::digest(bytes)[..16].try_into().unwrap()
}
fn snapshot(dir: &Path, run: i64) -> Result<(Facts, Id, Duration)> {
    let row = store::history(dir)?
        .into_iter()
        .find(|r| r.id == run && r.status == "complete" && r.files > 0)
        .ok_or("no complete sample")?;
    let scope: Vec<u8> =
        store::control(dir)?.query_row("SELECT scope FROM baselines WHERE id=?", [run], |r| {
            r.get(0)
        })?;
    store::published(dir, run, |_| Ok(()))?;
    let age = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .checked_sub(row.started.try_into()?)
        .ok_or("future")?;
    if age >= 600 {
        return Err("expired".into());
    }
    let facts = Facts::Inventory {
        files: row.files,
        bytes: row.bytes,
        allocated: row.allocated,
        errors: row.errors,
        excluded: row.excluded,
        offline: row.offline,
        links: row.links,
    };
    Ok((facts, tag(&scope), Duration::from_secs(600 - age)))
}
pub struct Conversation {
    pub facts: Facts,
    run: i64,
    provider: Settings,
    key: Selection,
    context: Explanation,
}
impl Conversation {
    pub fn start(dir: &Path, run: i64) -> Result<Self> {
        let provider = settings(dir)?.ok_or("no provider")?;
        let (facts, scope, ttl) = snapshot(dir, run)?;
        let grant = store::control(dir)?.query_row("SELECT randomblob(16)", [], |r| r.get(0))?;
        let endpoint = tag(&serde_json::to_vec(&provider.endpoint)?);
        let key = Selection {
            // Loopback can be a proxy. Every turn still needs explicit review.
            route: ModelRoute {
                endpoint,
                model: tag(&serde_json::to_vec(&provider.model)?),
                protocol: match provider.endpoint.protocol {
                    Protocol::Ollama => super::Protocol::Ollama,
                    Protocol::Compatible => super::Protocol::OpenAiCompatible,
                },
                purpose: super::Purpose::Explain,
                authentication: Authentication::NoKeyRequired,
                destination: Destination::External(endpoint),
                approved_external: Some(endpoint),
                revision: u64::from_le_bytes(tag(&serde_json::to_vec(&provider)?)[..8].try_into()?)
                    .max(1),
            },
            source: Source::Vault,
            device: tag(dir.as_os_str().as_encoded_bytes()),
            project: scope,
            target: tag(&run.to_le_bytes()),
            repository: None,
            provider: tag(&serde_json::to_vec(&provider)?),
            grant,
        };
        let now = Instant::now();
        let context = Explanation::select(key, facts, now, now + ttl)?;
        Ok(Self {
            facts,
            run,
            provider,
            key,
            context,
        })
    }
    pub fn clear(&self) {
        self.context.clear()
    }
    pub fn ask(&self, dir: &Path, question: &str, active: impl Fn() -> bool) -> Result<Assessment> {
        self.ask_reviewed(dir, question, active, |_, _, _| false)
    }
    pub fn ask_reviewed(
        &self,
        dir: &Path,
        question: &str,
        active: impl Fn() -> bool,
        review: impl FnOnce(&Settings, Input<'_>, Instant) -> bool,
    ) -> Result<Assessment> {
        let current = || {
            if !active() || settings(dir).ok().flatten().as_ref() != Some(&self.provider) {
                return None;
            }
            let (facts, scope, _) = snapshot(dir, self.run).ok()?;
            (facts == self.facts && scope == self.key.project).then_some(self.key)
        };
        self.context.ask_reviewed(
            question,
            current,
            |_, input, until| review(&self.provider, input, until),
            |input| {
                self.provider
                    .infer(self.provider.endpoint.addr()?, input, || {
                        current().is_some()
                    })
            },
        )
    }
}
#[cfg(test)]
mod tests;
