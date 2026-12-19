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
    for tool in [Tool::Codex, Tool::Dsh] {
        let package = r.reviewed(tool, true)?;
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
