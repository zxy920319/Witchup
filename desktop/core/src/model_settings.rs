//! Local preferences. Only an explicit, individually reviewed CPU question can send data.
pub mod assistant;
pub mod calls;
pub mod cpu;
pub mod space;
pub mod workspace;
use crate::{Result, explanation::Protocol, store};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Use {
    Default,
    Explain,
    TicketReview,
}
impl Use {
    fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Explain => "explain",
            Self::TicketReview => "ticket_review",
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Credential {
    Anonymous,
    // A logical slot scoped to this purpose and configuration revision.
    // Selecting it does not assert that a credential exists.
    ProtectedSlot,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preference {
    protocol: Protocol,
    endpoint: String,
    model: String,
    timeout_seconds: u16,
    credential: Credential,
}
impl Preference {
    fn check_native(&self) -> Result<bool> {
        use crate::tools::harness;
        let installed = match self.protocol {
            Protocol::Codex => harness::codex_available()?,
            Protocol::Dsh => harness::dsh_available()?,
            Protocol::Agy => harness::agy_available()?,
            Protocol::Grok => harness::grok_available()?,
            Protocol::Codebuddy => harness::codebuddy_available()?,
            Protocol::Ollama | Protocol::OpenAiCompatible => return Ok(false),
        };
        if !installed {
            return Err("selected CLI unavailable".into());
        }
        Ok(true)
    }

    fn catalog_entry(&self) -> bool {
        matches!(self.protocol, Protocol::Ollama | Protocol::OpenAiCompatible)
            && matches!(self.credential, Credential::Anonymous)
            && self.validate().is_ok()
    }

    fn validate(&self) -> Result<()> {
        if self.protocol == Protocol::Codex {
            return if self.endpoint == "codex://local"
                && self.model == "Codex (OpenAI)"
                && matches!(self.credential, Credential::Anonymous)
                && self.timeout_seconds == 90
            {
                Ok(())
            } else {
                Err("invalid Codex configuration".into())
            };
        }
        if self.protocol == Protocol::Dsh {
            return if self.endpoint == "dsh://local"
                && self.model == "DeepSeek Harness (DeepSeek)"
                && matches!(self.credential, Credential::Anonymous)
                && self.timeout_seconds == 90
            {
                Ok(())
            } else {
                Err("invalid DSH configuration".into())
            };
        }
        if self.protocol == Protocol::Agy {
            return if self.endpoint == "agy://local"
                && self.model == "Antigravity (Google)"
                && matches!(self.credential, Credential::Anonymous)
                && self.timeout_seconds == 90
            {
                Ok(())
            } else {
                Err("invalid Antigravity configuration".into())
            };
        }
        if self.protocol == Protocol::Grok {
            return if self.endpoint == "grok://local"
                && self.model == "Grok (xAI)"
                && matches!(self.credential, Credential::Anonymous)
                && self.timeout_seconds == 90
            {
                Ok(())
            } else {
                Err("invalid Grok configuration".into())
            };
        }
        if self.protocol == Protocol::Codebuddy {
            return if self.endpoint == "codebuddy://local"
                && self.model == "CodeBuddy (Tencent)"
                && matches!(self.credential, Credential::Anonymous)
                && self.timeout_seconds == 90
            {
                Ok(())
            } else {
                Err("invalid CodeBuddy configuration".into())
            };
        }
        let endpoint = &self.endpoint;
        if endpoint.len() > 512
            || !endpoint.is_ascii()
            || endpoint.bytes().any(|b| b <= 32 || b == 127)
            || endpoint.contains(['@', '?', '#', '\\', '%'])
        {
            return Err("invalid endpoint".into());
        }
        let url = url::Url::parse(endpoint).map_err(|_| "invalid endpoint")?;
        let loopback = match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            Some(url::Host::Domain("localhost")) => true,
            _ => false,
        };
        // Even a loopback proxy still needs independent egress verification.
        if !url.has_host()
            || url.port() == Some(0)
            || !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
            || url.as_str().trim_end_matches('/') != endpoint.trim_end_matches('/')
            || !matches!(url.path(), "/" | "/v1" | "/v1/" | "/api" | "/api/")
        {
            return Err("unsupported endpoint".into());
        }
        if !(1..=300).contains(&self.timeout_seconds)
            || self.model.is_empty()
            || self.model.len() > 160
            || self.model.split(['/', ':']).any(|segment| {
                segment
                    .get(..3)
                    .is_some_and(|s| s.eq_ignore_ascii_case("sk-"))
            })
            || !self
                .model
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
        {
            return Err("invalid model settings".into());
        }
        Ok(())
    }
}

// Some local servers omit optional completion metadata. If present, it must
// describe a single final text answer, even when a partial answer parses as JSON.
fn completion(protocol: Protocol, bytes: &[u8]) -> std::result::Result<String, &'static str> {
    crate::unique::check(bytes).map_err(|_| "invalid")?;
    let response: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| "invalid")?;
    if !response["error"].is_null() {
        return Err("invalid");
    }
    let (answer, finish) = match protocol {
        Protocol::Ollama => {
            if response.get("done").is_some_and(|done| done != true) {
                return Err("truncated");
            }
            (&response, response.get("done_reason"))
        }
        Protocol::OpenAiCompatible => {
            let [choice] = response["choices"].as_array().ok_or("invalid")?.as_slice() else {
                return Err("invalid");
            };
            (choice, choice.get("finish_reason"))
        }
        _ => return Err("invalid"),
    };
    if let Some(reason) = finish {
        match reason.as_str() {
            Some("stop") => {}
            Some("length") => return Err("truncated"),
            _ => return Err("invalid"),
        }
    }
    let message = &answer["message"];
    if !answer["error"].is_null()
        || message.get("role").is_some_and(|role| role != "assistant")
        || !message["refusal"].is_null()
        || !message["function_call"].is_null()
        || !(message["tool_calls"].is_null()
            || message["tool_calls"].as_array().is_some_and(Vec::is_empty))
    {
        return Err("invalid");
    }
    Ok(message["content"].as_str().ok_or("invalid")?.to_owned())
}

#[derive(Serialize)]
pub struct Saved {
    slot: Option<String>,
    revision: u32,
    invalid: bool,
    preference: Option<Preference>,
}

fn open(dir: &Path) -> Result<rusqlite::Connection> {
    let c = store::control(dir)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS model_preferences (
        purpose TEXT PRIMARY KEY, revision INTEGER NOT NULL, preference TEXT
    );
    CREATE TABLE IF NOT EXISTS ai_catalog (preference TEXT PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS model_last_call (
        purpose TEXT PRIMARY KEY, binding BLOB NOT NULL, attempt TEXT NOT NULL,
        outcome TEXT NOT NULL, recorded_at INTEGER NOT NULL
    )",
    )?;
    Ok(c)
}

pub fn catalog(dir: &Path, remove: Option<Preference>) -> Result<Vec<Preference>> {
    let c = open(dir)?;
    if let Some(p) = remove {
        p.validate()?;
        c.execute(
            "DELETE FROM ai_catalog WHERE preference=?1",
            [serde_json::to_string(&p)?],
        )?;
    }
    let mut stmt = c.prepare("SELECT preference FROM ai_catalog ORDER BY rowid DESC")?;
    let mut list = Vec::new();
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
        if let Ok(p) = serde_json::from_str::<Preference>(&row?) {
            if p.catalog_entry() {
                list.push(p)
            }
        }
    }
    Ok(list)
}

pub fn read(dir: &Path, purpose: Use) -> Result<Saved> {
    let c = open(dir)?;
    let (revision, raw): (u32, Option<String>) = c
        .query_row(
            "SELECT revision,preference FROM model_preferences WHERE purpose=?",
            [purpose.key()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((0, None));
    // Keep an unreadable profile clearable without serializing its content.
    let preference = raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<Preference>(s).ok())
        .filter(|p| p.validate().is_ok());
    Ok(Saved {
        slot: cpu::slot(purpose, revision, preference.as_ref()),
        revision,
        invalid: raw.is_some() && preference.is_none(),
        preference,
    })
}

/// Keep the override revision separate so removing an override during a request
/// invalidates it even if the default happens to have the same model and revision.
pub fn effective(dir: &Path, purpose: Use) -> Result<(u32, Saved)> {
    let own = read(dir, purpose)?;
    if own.invalid || own.preference.is_some() || matches!(purpose, Use::Default) {
        return Ok((own.revision, own));
    }
    Ok((own.revision, read(dir, Use::Default)?))
}

// Coordinate registration and settings writes in this desktop process. Never
// hold this mutex across a model request, user decision or network operation.
static ACTIVITY: std::sync::Mutex<[usize; 2]> = std::sync::Mutex::new([0; 2]);

struct Activity(usize);
impl Activity {
    fn begin(purpose: Use) -> Self {
        let index = usize::from(matches!(purpose, Use::TicketReview));
        ACTIVITY.lock().unwrap_or_else(|e| e.into_inner())[index] += 1;
        Self(index)
    }
}
impl Drop for Activity {
    fn drop(&mut self) {
        ACTIVITY.lock().unwrap_or_else(|e| e.into_inner())[self.0] -= 1;
    }
}

fn affected(dir: &Path, purpose: Use, active: &[usize; 2]) -> Result<bool> {
    Ok(match purpose {
        Use::Default => active[0] > 0 || (active[1] > 0 && read(dir, Use::TicketReview)?.preference.is_none()),
        Use::Explain => active[0] > 0,
        // A space or workspace analysis can explicitly select the review profile.
        Use::TicketReview => active[1] > 0 || active[0] > 0,
    })
}

pub fn change_impact(dir: &Path, purpose: Use) -> Result<bool> {
    let active = ACTIVITY.lock().map_err(|_| "activity unavailable")?;
    affected(dir, purpose, &active)
}

pub fn update_reviewed(
    dir: &Path,
    purpose: Use,
    expected: u32,
    preference: Option<Preference>,
    acknowledged: bool,
) -> Result<Option<Saved>> {
    let active = ACTIVITY.lock().map_err(|_| "activity unavailable")?;
    if !acknowledged && affected(dir, purpose, &active)? {
        return Ok(None);
    }
    update(dir, purpose, expected, preference).map(Some)
}

#[test]
fn active_analysis_requires_consent_before_changing_a_revision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let _job = Activity::begin(Use::Explain);
    assert!(change_impact(dir.path(), Use::Default)?);
    assert!(update_reviewed(dir.path(), Use::Default, 0, None, false)?.is_none());
    assert_eq!(read(dir.path(), Use::Default)?.revision, 0);
    assert_eq!(update_reviewed(dir.path(), Use::Default, 0, None, true)?.unwrap().revision, 1);
    assert!(update_reviewed(dir.path(), Use::Default, 0, None, true).is_err());
    Ok(())
}

pub fn update(
    dir: &Path,
    purpose: Use,
    expected: u32,
    preference: Option<Preference>,
) -> Result<Saved> {
    if let Some(p) = &preference {
        p.validate()?;
        p.check_native()?;
    }
    let raw = preference.as_ref().map(serde_json::to_string).transpose()?;
    let revision = expected.checked_add(1).ok_or("revision exhausted")?;
    let mut db = open(dir)?;
    let c = db.transaction()?;
    let previous: Option<String> = c
        .query_row(
            "SELECT preference FROM model_preferences WHERE purpose=?1",
            [purpose.key()],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    // Keep a revision on clear so that stale windows cannot revive old settings.
    let changed = if expected == 0 {
        c.execute(
            "INSERT INTO model_preferences(purpose,revision,preference) VALUES(?1,1,?2)
            ON CONFLICT(purpose) DO NOTHING",
            params![purpose.key(), raw],
        )?
    } else {
        c.execute("UPDATE model_preferences SET revision=?1,preference=?2 WHERE purpose=?3 AND revision=?4",
            params![revision,raw,purpose.key(),expected])?
    };
    if changed != 1 {
        return Err("settings changed".into());
    }
    if preference.is_some() {
        for value in [previous, raw].into_iter().flatten() {
            if let Ok(p) = serde_json::from_str::<Preference>(&value) {
                if p.catalog_entry() {
                    c.execute(
                        "INSERT OR IGNORE INTO ai_catalog(preference) VALUES(?1)",
                        [serde_json::to_string(&p)?],
                    )?;
                }
            }
        }
    } else if let Some(previous) = previous {
        c.execute("DELETE FROM ai_catalog WHERE preference=?1", [previous])?;
    }
    c.commit()?;
    Ok(Saved {
        slot: cpu::slot(purpose, revision, preference.as_ref()),
        revision,
        invalid: false,
        preference,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn reply_once(
        server: std::net::TcpListener,
        body: String,
    ) -> std::thread::JoinHandle<String> {
        use std::{
            io::{Read, Write},
            time::Duration,
        };
        std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut data = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = client.read(&mut buf).unwrap();
                assert!(n > 0);
                data.extend_from_slice(&buf[..n]);
                if let Some(idx) = data.windows(4).position(|w| w == b"\r\n\r\n")
                    && serde_json::from_slice::<serde_json::Value>(&data[idx + 4..]).is_ok()
                {
                    break;
                }
            }
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
            String::from_utf8(data).unwrap()
        })
    }

    #[test]
    fn catalog_retains_switched_models_but_never_copies_credentials() -> Result<()> {
        let d = tempfile::tempdir()?;
        let path = d.path();
        update(path, Use::Default, 0, Some(sample("http://localhost:8080")))?;
        update(
            path,
            Use::Default,
            1,
            Some(sample("http://localhost:11434")),
        )?;
        let mut secret = sample("https://example.org");
        secret.credential = Credential::ProtectedSlot;
        update(path, Use::Explain, 0, Some(secret))?;
        assert_eq!(catalog(path, None)?.len(), 2);
        assert_eq!(
            catalog(path, Some(sample("http://localhost:8080")))?.len(),
            1
        );
        Ok(())
    }
    #[test]
    fn default_and_overrides() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        update(
            path,
            Use::Default,
            0,
            Some(sample("http://localhost:11434")),
        )?;
        update(path, Use::Explain, 0, Some(sample("http://localhost:8080")))?;
        let route =
            |purpose| -> Result<_> { Ok(effective(path, purpose)?.1.preference.unwrap().endpoint) };
        assert_eq!(route(Use::TicketReview)?, "http://localhost:11434");
        assert_eq!(route(Use::Explain)?, "http://localhost:8080");
        update(path, Use::Explain, 1, None)?;
        assert_eq!(route(Use::Explain)?, "http://localhost:11434");
        update(path, Use::Default, 1, None)?;
        assert!(effective(path, Use::Explain)?.1.preference.is_none());
        Ok(())
    }
    fn sample(endpoint: &str) -> Preference {
        Preference {
            protocol: Protocol::Ollama,
            endpoint: endpoint.into(),
            model: "local/model:7b".into(),
            timeout_seconds: 30,
            credential: Credential::Anonymous,
        }
    }
    #[test]
    fn local_settings_are_separate_and_stale_writes_cannot_restore_them() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let pref = || Some(sample("http://127.0.0.1:11434"));
        assert!(update(path, Use::Explain, 3, pref()).is_err());
        update(path, Use::Explain, 0, pref())?;
        assert!(read(path, Use::Explain)?.preference.is_some());
        assert!(read(path, Use::TicketReview)?.preference.is_none());
        assert!(update(path, Use::Explain, 0, pref()).is_err());
        update(path, Use::Explain, 1, None)?;
        assert!(update(path, Use::Explain, 1, pref()).is_err());
        assert!(read(path, Use::Explain)?.preference.is_none());
        assert_eq!(read(path, Use::Explain)?.revision, 2);
        Ok(())
    }
    #[test]
    fn invalid_legacy_values_are_hidden_and_clearable_by_revision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let mut bad = sample("https://model.invalid");
        bad.model = "org/SK-private-test".into();
        let raw = serde_json::to_string(&bad)?;
        assert!(update(path, Use::Explain, 0, Some(bad)).is_err());
        let db = open(path)?;
        db.execute("INSERT INTO model_preferences VALUES('explain',7,?)", [raw])?;
        let saved = read(path, Use::Explain)?;
        assert!(saved.invalid && saved.preference.is_none());
        assert!(!serde_json::to_string(&saved)?.contains("private-test"));
        assert!(update(path, Use::Explain, 6, None).is_err());
        update(path, Use::Explain, saved.revision, None)?;
        let cleared = read(path, Use::Explain)?;
        assert!(!cleared.invalid && cleared.revision == 8 && cleared.preference.is_none());
        Ok(())
    }

    #[test]
    fn endpoints_do_not_accept_inline_credentials_or_unsafe_schemes() -> Result<()> {
        for s in [
            "https://model.invalid/v1",
            "http://[::1]:11434/api",
            "http://localhost:11434",
        ] {
            sample(s).validate()?;
        }
        for s in [
            "https://a:b@model.invalid",
            "https://model.invalid/v1?key=test",
            "https://model.invalid/#x",
            "http://model.invalid",
            "file:///local",
            "http://127.1",
            "http://localhost:0",
            "https://model.invalid/private/token",
            "http://localhost/../api",
        ] {
            assert!(sample(s).validate().is_err());
        }
        let mut p = sample("https://model.invalid/v1");
        p.credential = Credential::ProtectedSlot;
        p.protocol = Protocol::OpenAiCompatible;
        p.validate()?;
        let mut raw = serde_json::to_value(&p)?;
        raw["api_key"] = serde_json::json!("dummy");
        assert!(serde_json::from_value::<Preference>(raw).is_err());
        assert!(serde_json::from_str::<Use>(r#""delegated_run""#).is_err());
        for timeout in [0, 301] {
            p.timeout_seconds = timeout;
            assert!(p.validate().is_err());
        }
        Ok(())
    }
}
