use std::io::Read;
use witchup_core::{Result, tools::bridge::Binding};
fn main() -> Result<()> {
    let mut b = Vec::new();
    std::io::stdin().take(1025).read_to_end(&mut b)?;
    let binding = Binding::parse(&b)?;
    if std::env::args().nth(1).as_deref() == Some("--dependencies") {
        println!("verified dependencies={} writes=0", binding.eligibility()?);
        return Ok(());
    }
    binding.reconcile()?;
    println!("client grant=matched active_execution=matched writes=0");
    Ok(())
}
