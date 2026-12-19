//! Single public coding exercise. The installed CLI gets a fresh empty cwd,
//! a fixed schema and a read-only turn. It never writes the Git checkout.
use super::{
    Diagnostic, Outcome, Package, Preflight, Result, Tool, Workspace, check_native, codex_args,
    diagnostic, inspect, readonly_probe,
};
use crate::{
    coordinator::{Event, Ledger},
    delegation::{Accepted, Capability, Desktop, Request},
    tools::{events, process::Interrupted},
};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
mod filter;
pub(in crate::tools) use filter::Tree;

const QUESTION:&[u8]=br#"Return one Rust boolean expression for invalid input. The variable filter has type &str. Reject values over 512 bytes or containing an embedded NUL. Use filter.len() first, then ||, then filter.contains with a Rust character literal for NUL. No other code, commentary, tools, files or external actions. Put the expression in the predicate field."#;
const SCHEMA:&[u8]=br#"{"type":"object","properties":{"predicate":{"type":"string"}},"required":["predicate"],"additionalProperties":false}"#;
const PREDICATE: &str = r"filter.len() > 512 || filter.contains('\0')";
fn hash(b: impl AsRef<[u8]>) -> [u8; 32] {
    Sha256::digest(b).into()
}
pub(in crate::tools) fn input() -> [u8; 32] {
    hash(
        [
            hash(QUESTION),
            hash(SCHEMA),
            hash(PREDICATE),
            hash(codex_args().join("\0")),
        ]
        .concat(),
    )
}
/// Native test launcher only. Return commitments, no file or model data.
pub fn commitments() -> Result<([u8; 32], [u8; 32])> {
    Ok((Tree::open(false)?.baseline.fingerprint(), input()))
}
fn matches_answer(s: &str) -> bool {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Answer {
        predicate: String,
    }
    serde_json::from_str::<Answer>(s).is_ok_and(|a| a.predicate == PREDICATE)
}
pub(in crate::tools) fn supervised(
    package: &Package,
    desk: &Desktop,
    ledger: &mut Ledger,
    r: &Request,
    approval: impl Fn(&Request) -> bool,
    running: impl FnOnce(&Ledger) -> Result<()>,
) -> Result<bool> {
    if package.tool() != Tool::Codex
        || r.grant.offer.capability != Capability::CodexFilterChange
        || r.input != input()
        || !approval(r)
    {
        return Err("unbound coding exercise".into());
    }
    let tree = Tree::open(false)?;
    if tree.baseline.fingerprint() != r.baseline {
        return Err("baseline changed".into());
    }
    let cap = inspect(package)?;
    if !cap.version
        || !cap.json
        || !cap.permission_flag
        || !cap.policy_flag
        || cap.diagnostic_bytes != 0
        || !matches!(
            check_native(package)?,
            Preflight::Codex {
                authenticated: true,
                flags: true,
                diag: Diagnostic::None
            }
        )
        || !matches!(readonly_probe(package)?, (0, Diagnostic::None, true))
        || !approval(r)
    {
        return Err("prerequisites unavailable".into());
    }
    let mut w = Workspace::new()?;
    let schema = w.dir.path().join("filter.schema.json");
    std::fs::write(&schema, SCHEMA)?;
    w._pins
        .file(&schema, &format!("{:x}", Sha256::digest(SCHEMA)))?;
    let mut args = codex_args();
    args.pop();
    args.extend(["--output-schema", r"..\filter.schema.json", "-"]);
    let Accepted::New { permit, intent } = desk.admit(ledger, r, true, &approval)? else {
        return Err("duplicate".into());
    };
    let live = || permit.matches(r) && approval(r) && permit.valid();
    ledger.record(
        &intent,
        Event::Approved,
        tree.bound(r.worktree).fingerprint(),
        live,
    )?;
    let shared = RefCell::new(&mut *ledger);
    let result = w.observed(
        package,
        &args,
        super::Access::Profile,
        QUESTION,
        (
            |child| {
                let mut l = shared.borrow_mut();
                l.receipt(&intent, child, package.hash(), live)?;
                if !l.owns(&intent, child)? {
                    return Err("launch receipt lost".into());
                }
                Ok(())
            },
            live,
            || running(&shared.borrow()),
        ),
    );
    let out = match result {
        Err(e) if e.is::<Interrupted>() => {
            let child = e.downcast_ref::<Interrupted>().unwrap().0;
            if !ledger.owns(&intent, child)? {
                return Err("unconfirmed stop".into());
            }
            ledger.record(&intent, Event::Cancelled, intent.digest, || true)?;
            return Ok(false);
        }
        other => other?,
    };
    let outcome = events::assess_message(Tool::Codex, &out.stdout, out.code, matches_answer);
    let notices = diagnostic::findings(&out.stdout)?;
    let reviewed = diagnostic::review(outcome, &notices, out.diagnostic);
    let accepted = matches!(reviewed, Outcome::VerifiedSample)
        || (reviewed == Outcome::Proposal && out.diagnostic == Diagnostic::None);
    if !accepted
        || std::fs::read_dir(w.dir.path().join("work"))?
            .next()
            .is_some()
    {
        ledger.record(&intent, Event::Unknown, hash(b"unverified filter"), live)?;
        return Err("unconfirmed proposal".into());
    }
    // A validated answer is only eligible for a separate, visible decision.
    ledger.record(&intent, Event::Result, hash(&tree.change), live)?;
    ledger.record(
        &intent,
        Event::Exited,
        hash(format!(
            "{reviewed:?}/{notices:?}/{:?}/{}",
            out.diagnostic, out.code
        )),
        live,
    )?;
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_predicate_only() {
        let good = serde_json::json!({"predicate":PREDICATE}).to_string();
        assert!(matches_answer(&good));
        for other in [
            good.replace("512", "513"),
            good.replace("512", "512 || true"),
            good.replace("||", "&&"),
            good.replace("{", "{\"path\":\"x\","),
            good.replace("{", "{\"predicate\":\"true\","),
        ] {
            assert!(!matches_answer(&other))
        }
    }
}
