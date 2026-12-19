//! Local preferences. Only an explicit, individually reviewed CPU question can send data.
pub mod cpu;
use crate::{Result, explanation::Protocol, store};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Use {
    Explain,
    TicketReview,
}
impl Use {
    fn key(self) -> &'static str {
        match self {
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
    fn validate(&self) -> Result<()> {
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
    )",
    )?;
    Ok(c)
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

pub fn update(
    dir: &Path,
    purpose: Use,
    expected: u32,
    preference: Option<Preference>,
) -> Result<Saved> {
    if let Some(p) = &preference {
        p.validate()?;
    }
    let raw = preference.as_ref().map(serde_json::to_string).transpose()?;
    let revision = expected.checked_add(1).ok_or("revision exhausted")?;
    let c = open(dir)?;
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
