use std::io::Read;
use witchup_core::{Result, tools::bridge::Binding};
fn main() -> Result<()> {
    let mut b = Vec::new();
    std::io::stdin().take(1025).read_to_end(&mut b)?;
    let binding = Binding::parse(&b)?;
    binding.reconcile()?;
    println!("client grant=matched active_execution=matched writes=0");
    Ok(())
}
