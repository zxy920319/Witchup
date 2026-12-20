//! Exact notice templates for the pinned 0.175.0 CLI. No diagnostic text,
//! configuration paths, derived secret hashes or model text are persisted.
//! Sources at openai/codex tag rust-v0.175.0, codex-rs/features/src/lib.rs,
//! code-mode/src/disabled.rs and core/src/tools/code_mode/mod.rs.
use super::{Diagnostic, Outcome, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    HostSkillDiscoverySkipped,
    CodeModeClosed,
    DirectFallback,
    Unreviewed,
}
const DEV: &str = "676d3025086bdce1f3a3ac67349a5a729c51db80a51e79699f55c81ecd2e2669";
const CLOSED: &str = "098e801ebc95c9c7312a945849442846324dcf639365a297313248993822711b";
const FALLBACK: &str = "722079a97f82a0ce348b5e33e2a8f2218438f146d62f27ba267283a3c9befa7d";

fn classify(message: &str, config: &str) -> Notice {
    use Notice::*;
    let digest = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()));
    if !config.is_empty()
        && message
            .strip_suffix('.')
            .and_then(|s| s.strip_suffix(config))
            .is_some_and(|s| digest(s) == DEV)
    {
        return HostSkillDiscoverySkipped;
    }
    match digest(message).as_str() {
        CLOSED => CodeModeClosed,
        FALLBACK => DirectFallback,
        _ => Unreviewed,
    }
}
pub(super) fn findings(bytes: &[u8]) -> Result<Vec<Notice>> {
    let config = super::super::package::profile()?.join(r".codex\config.toml");
    let mut result = Vec::new();
    for line in bytes.split(|x| *x == b'\n').filter(|x| !x.is_empty()) {
        if line.len() > 32768 || result.len() >= 32 {
            return Err("diagnostic bound".into());
        }
        crate::unique::check(line).map_err(|_| "invalid diagnostic frame")?;
        let v: Value = serde_json::from_slice(line)?;
        if v["type"] == "item.completed" && v["item"]["type"] == "error" {
            result.push(classify(
                v["item"]["message"].as_str().ok_or("missing diagnostic")?,
                config.to_str().ok_or("invalid path")?,
            ))
        }
    }
    Ok(result)
}
/// Only a result for the fixed, no-effect challenge. Never a write approval.
/// Preserve the distinction from a clean turn, including unclassified stderr.
pub(super) fn review(outcome: Outcome, notices: &[Notice], diagnostic: Diagnostic) -> Outcome {
    use Notice::*;
    if notices.contains(&DirectFallback)
        || matches!(
            diagnostic,
            Diagnostic::Permissions
                | Diagnostic::Sandbox
                | Diagnostic::Authentication
                | Diagnostic::PackageIdentity
                | Diagnostic::Arguments
        )
    {
        return Outcome::PolicyNotice;
    }
    if outcome == Outcome::ProposalWithNotice
        && matches!(
            notices,
            [HostSkillDiscoverySkipped, CodeModeClosed]
                | [CodeModeClosed, HostSkillDiscoverySkipped]
        )
    {
        return Outcome::VerifiedSample;
    }
    outcome
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_partial_or_fallback_acceptance() {
        use Notice::*;
        let pair = [HostSkillDiscoverySkipped, CodeModeClosed];
        let f = |v: &[Notice]| review(Outcome::ProposalWithNotice, v, Diagnostic::None);
        assert_eq!(f(&pair), Outcome::VerifiedSample);
        for bad in [
            &pair[..1],
            &[Unreviewed, CodeModeClosed],
            &[HostSkillDiscoverySkipped, DirectFallback],
            &[HostSkillDiscoverySkipped, CodeModeClosed, Unreviewed],
        ] {
            assert_ne!(f(bad), Outcome::VerifiedSample)
        }
        assert_eq!(
            review(Outcome::ToolEvent, &pair, Diagnostic::None),
            Outcome::ToolEvent
        );
        assert_eq!(
            review(Outcome::ProposalWithNotice, &pair, Diagnostic::Sandbox),
            Outcome::PolicyNotice
        );
        assert_eq!(classify("code_mode_host disabled", "x"), Unreviewed);
    }
}
