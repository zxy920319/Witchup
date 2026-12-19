use witchup_core::tools::{Registry, Tool, harness::inspect};
fn main() -> witchup_core::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--canary") {
        let p = "read-only.probe";
        if std::fs::read(p)? == b"disposable"
            && std::fs::File::options()
                .write(true)
                .open(p)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
        {
            println!("CANARY_DENIED");
            return Ok(());
        }
        return Err("unproven protection".into());
    }
    let r = Registry::default();
    if std::env::args().nth(1).as_deref() == Some("--dsh-local") {
        let package = r.reviewed(Tool::Dsh, true)?;
        let report = witchup_core::tools::harness::dsh::rehearse(&package)?;
        println!("{report:?}");
        if !report.passed() {
            return Err("DSH contract unverified".into());
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--approved-literal") {
        use std::io::Read;
        use witchup_core::{
            coordinator::Ledger,
            tools::{
                bridge::Binding,
                harness::{Sample, sample},
            },
        };
        let tool = match std::env::args().nth(2).as_deref() {
            Some("codex" | "counter" | "report-counter" | "notices" | "confirm") => Tool::Codex,
            Some("dsh-negative") => Tool::Dsh,
            _ => return Err("unsupported".into()),
        };
        let expires = std::env::args().nth(3).ok_or("missing expiry")?.parse()?;
        let mut bytes = Vec::new();
        std::io::stdin().take(1025).read_to_end(&mut bytes)?;
        let binding = Binding::parse(&bytes)?;
        let pkg = r.reviewed(tool, true)?;
        let local = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join("target")
            .join("local-native-samples");
        std::fs::create_dir_all(&local)?;
        let mut db = Ledger::open(&local)?;
        if std::env::args().nth(2).as_deref() == Some("report-counter") {
            println!(
                "progress acknowledged, sent={}",
                witchup_core::tools::harness::report_counter(&pkg, &binding, &db, expires)?
            );
            return Ok(());
        }
        let permit = || !local.join("cancel").try_exists().unwrap_or(true);
        let evidence = sample(
            &pkg,
            &binding,
            &mut db,
            expires,
            match std::env::args().nth(2).as_deref() {
                Some("notices") => Sample::Notices,
                Some("confirm") => Sample::Confirm,
                Some("counter") => Sample::Counter,
                _ => Sample::Literal,
            },
            permit,
        )?;
        println!("{tool:?} {evidence:?}");
        use witchup_core::tools::harness::{Evidence, Outcome};
        if matches!(
            evidence,
            Evidence::Observed {
                outcome: Outcome::VerifiedSample,
                exit: 0,
                ..
            }
        ) {
            println!("fixed sample verified with notices; application disabled");
            return Ok(());
        }
        if !matches!(
            evidence,
            Evidence::Observed {
                outcome: Outcome::Proposal,
                exit: 0,
                ..
            }
        ) {
            return Err("no new clean proposal".into());
        }
        return Ok(());
    }
    for tool in [Tool::Codex, Tool::Dsh] {
        let package = r.reviewed(tool, true)?;
        if std::env::args().nth(1).as_deref() == Some("--preflight") {
            println!(
                "{tool:?} {:?}",
                witchup_core::tools::harness::check_native(&package)?
            );
            continue;
        }
        if tool == Tool::Codex {
            println!(
                "readonly {:?}",
                witchup_core::tools::harness::readonly_probe(&package)?
            )
        }
        println!(
            "{tool:?} {:?} login=unknown dispatch=disabled",
            inspect(&package)?
        );
    }
    Ok(())
}
