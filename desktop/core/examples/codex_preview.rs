fn main() -> witchup_core::Result<()> {
    let (base, input) = witchup_core::tools::harness::codex::commitments()?;
    for bytes in [base, input] {
        for b in bytes {
            print!("{b:02x}")
        }
        println!();
    }
    Ok(())
}
