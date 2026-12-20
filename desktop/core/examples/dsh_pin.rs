//! Test-only guard for the independent Windows Client fixture. Holds the
//! verified installation open. Never starts, locates or controls a session.
use std::io::{self, Write};
use witchup_core::{
    Result,
    tools::{Tool, package::Package},
};
fn main() -> Result<()> {
    let package = Package::verify(Tool::Dsh)?;
    if package.pinned_files() != 1770 {
        return Err("unexpected release".into());
    }
    println!("pinned");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    if line.trim() != "done" {
        return Err("incomplete test".into());
    }
    package.recheck()
}
