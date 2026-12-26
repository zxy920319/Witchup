//! One local observation per purpose. Never consulted by authorization, routing,
//! installation checks or execution. No prompt, response, account or path is stored.
use super::{Preference, Protocol, Saved, Use, effective, open, read};
use crate::{Result, tools::Tool};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;

// Provider details may contain paths or credentials. Only return known codes.
pub(super) fn failure(reason: &str) -> &'static str {
    match reason {
        "authentication" => "login",
        "input too large" => "length",
        "invalid report" | "invalid content" | "unexpected fields" | "invalid answer" => "invalid",
        "offline" => "offline",
        "timeout" => "timeout",
        "cancelled" => "changed",
        _ => "provider",
    }
}

#[derive(Serialize)]
pub struct View {
    #[serde(flatten)]
    saved: Saved,
    pub last_call: Option<Observation>,
}

#[derive(Serialize)]
pub struct Observation {
    pub protocol: Protocol,
    pub version: &'static str,
    pub model: Option<&'static str>,
    pub revision: u32,
    pub recorded_at: i64,
    pub outcome: String,
}

// Only reviewed, pinned CLI packages have a version we can bind to. For an
// opaque CLI default this is evidence about the route, not a particular model.
fn identity(p: &Preference) -> Option<(&'static str, Option<&'static str>)> {
    let tool = match p.protocol {
        Protocol::Dsh => Tool::Dsh,
        Protocol::Agy => Tool::Agy,
        Protocol::Codex => Tool::Codex,
        Protocol::Grok => Tool::Grok,
        _ => return None,
    };
    Some((
        tool.profile()?.0,
        (tool == Tool::Dsh).then_some(crate::tools::harness::native::DSH_ACCOUNT_MODEL),
    ))
}

fn binding(purpose: Use, revisions: (u32, u32), p: &Preference) -> Result<[u8; 32]> {
    let bytes = serde_json::to_vec(&(purpose, revisions, p, identity(p)))?;
    Ok(Sha256::digest(bytes).into())
}

pub fn view(dir: &Path, purpose: Use) -> Result<View> {
    let saved = read(dir, purpose)?;
    let mut view = View {
        saved,
        last_call: None,
    };
    if matches!(purpose, Use::Default) || view.saved.invalid {
        return Ok(view);
    }
    let fallback;
    let selected = if view.saved.preference.is_some() {
        &view.saved
    } else {
        fallback = read(dir, Use::Default)?;
        &fallback
    };
    if let Some(p) = &selected.preference
        && let Some((version, model)) = identity(p)
    {
        let key = binding(purpose, (view.saved.revision, selected.revision), p)?;
        view.last_call = open(dir)?
            .query_row(
                "SELECT recorded_at, outcome FROM model_last_call WHERE purpose=? AND binding=?",
                params![purpose.key(), key],
                |r| {
                    Ok(Observation {
                        protocol: p.protocol,
                        version,
                        model,
                        revision: selected.revision,
                        recorded_at: r.get(0)?,
                        outcome: r.get(1)?,
                    })
                },
            )
            .optional()?;
    }
    Ok(view)
}

pub(super) struct Attempt<'a> {
    dir: &'a Path,
    id: String,
}

impl<'a> Attempt<'a> {
    // Called only after approval. One-off space/workspace choices must never
    // validate a different model saved as the effective analysis preference.
    pub(super) fn begin(
        dir: &'a Path,
        purpose: Use,
        matches: impl FnOnce((u32, u32), &Preference) -> bool,
    ) -> Option<Self> {
        let (own, saved) = effective(dir, purpose).ok()?;
        let p = saved.preference.as_ref()?;
        identity(p)?;
        let revisions = (own, saved.revision);
        if !matches(revisions, p) {
            return None;
        }
        let key = binding(purpose, revisions, p).ok()?;
        let id = super::assistant::id().ok()?;
        open(dir)
            .ok()?
            .execute(
                "INSERT OR REPLACE INTO model_last_call VALUES(?,?,?,'unconfirmed',unixepoch())",
                params![purpose.key(), key, id],
            )
            .ok()?;
        Some(Self { dir, id })
    }

    // A late completion must not overwrite a newer call. Interrupted calls
    // remain unconfirmed, including after process exit.
    pub(super) fn finish(self, result: &str) {
        let outcome = match result {
            "success" | "login" | "delivery" | "length" | "timeout" | "offline" => result,
            "format" | "invalid" | "fields" | "truncated" => "format",
            "changed" | "interrupted" => "interrupted",
            _ => "failed",
        };
        if let Ok(db) = open(self.dir) {
            let _ = db.execute(
                "UPDATE model_last_call SET outcome=?,recorded_at=unixepoch() WHERE attempt=?",
                params![outcome, self.id],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_settings::Credential;

    // Fixture profiles avoid package probes, login, and model execution.
    fn select(dir: &Path, purpose: Use, revision: u32) -> Result<()> {
        let p = Preference {
            protocol: Protocol::Dsh,
            endpoint: "dsh://local".into(),
            model: "DeepSeek Harness (DeepSeek)".into(),
            credential: Credential::Anonymous,
            timeout_seconds: 90,
        };
        p.validate()?;
        open(dir)?.execute(
            "INSERT OR REPLACE INTO model_preferences VALUES(?,?,?)",
            params![purpose.key(), revision, serde_json::to_string(&p)?],
        )?;
        Ok(())
    }

    #[test]
    fn history_is_bound_to_the_actual_tool_model_purpose_and_revisions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let d = dir.path();
        select(d, Use::Default, 1)?;
        assert!(view(d, Use::Explain)?.last_call.is_none());
        assert!(Attempt::begin(d, Use::Explain, |_, _| false).is_none());
        Attempt::begin(d, Use::Explain, |rev, p| {
            rev == (0, 1) && p.protocol == Protocol::Dsh
        })
        .unwrap()
        .finish("success");
        let recent = view(d, Use::Explain)?.last_call.unwrap();
        assert_eq!(recent.version, Tool::Dsh.profile().unwrap().0);
        assert_eq!(recent.model, Some("deepseek-flash"));
        assert_eq!(recent.outcome, "success");
        assert!(recent.recorded_at > 0);
        assert!(view(d, Use::TicketReview)?.last_call.is_none());
        assert!(view(d, Use::Default)?.last_call.is_none());
        // A different pinned route at the same revision cannot use this receipt.
        open(d)?.execute(
            "UPDATE model_preferences SET preference=? WHERE purpose='default'",
            [r#"{"protocol":"agy","endpoint":"agy://local","model":"Antigravity (Google)","timeout_seconds":90,"credential":"anonymous"}"#],
        )?;
        assert!(read(d, Use::Default)?.preference.is_some());
        assert!(view(d, Use::Explain)?.last_call.is_none());
        select(d, Use::Explain, 1)?;
        assert!(view(d, Use::Explain)?.last_call.is_none());
        Attempt::begin(d, Use::Explain, |_, _| true)
            .unwrap()
            .finish("success");
        select(d, Use::Default, 2)?;
        assert!(view(d, Use::Explain)?.last_call.is_some());
        super::super::update(d, Use::Explain, 1, None)?;
        assert!(view(d, Use::Explain)?.last_call.is_none());
        Ok(())
    }

    #[test]
    fn reopen_ignores_receipts_from_another_version_or_account_model() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let d = dir.path();
        select(d, Use::Default, 1)?;
        let p = read(d, Use::Default)?.preference.unwrap();
        let (version, model) = identity(&p).unwrap();
        Attempt::begin(d, Use::TicketReview, |_, _| true)
            .unwrap()
            .finish("success");
        // Simulate receipts written by earlier releases without changing either
        // settings revision. Include today's exact identity as a positive control.
        for (cli, account_model, visible) in [
            ("old-version", model, false),
            (version, Some("other-model"), false),
            (version, model, true),
        ] {
            let raw = serde_json::to_vec(&(Use::TicketReview, (0, 1), &p, (cli, account_model)))?;
            let db = open(d)?;
            db.execute(
                "UPDATE model_last_call SET binding=? WHERE purpose='ticket_review'",
                [Sha256::digest(raw).as_slice()],
            )?;
            db.close().map_err(|(_, e)| e)?;
            let reopened = view(d, Use::TicketReview)?;
            assert_eq!(reopened.last_call.is_some(), visible);
            assert!(reopened.saved.preference.is_none());
            assert_eq!(
                effective(d, Use::TicketReview)?.1.preference.unwrap().model,
                p.model
            );
        }
        Ok(())
    }

    #[test]
    fn failure_and_interruption_supersede_success_and_late_results_do_not_revive_it() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let d = dir.path();
        select(d, Use::TicketReview, 1)?;
        let start = || Attempt::begin(d, Use::TicketReview, |_, _| true).unwrap();
        let status = || {
            view(d, Use::TicketReview)
                .unwrap()
                .last_call
                .unwrap()
                .outcome
        };
        start().finish("success");
        let earlier = start();
        assert_eq!(status(), "unconfirmed");
        start().finish("login");
        earlier.finish("success");
        assert_eq!(status(), "login");
        start().finish("changed");
        assert_eq!(status(), "interrupted");
        start().finish("do not persist arbitrary provider output");
        assert_eq!(status(), "failed");
        start().finish("success");
        assert_eq!(status(), "success");
        select(d, Use::TicketReview, 2)?;
        assert!(view(d, Use::TicketReview)?.last_call.is_none());
        Ok(())
    }
}
