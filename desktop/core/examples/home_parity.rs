//! Offline fixed-time comparison. No profile or device access.
use witchup_core::{Result, observer::home::Session};
fn main() -> Result<()> {
    for line in std::io::stdin().lines() {
        let session = Session::open(&line?, true, |_| true)?;
        let choices = session.list();
        assert_eq!(choices.len(), 1);
        let stats = session.read(&choices[0].token, 100000)?;
        println!("{}", serde_json::to_string(&stats)?);
    }
    Ok(())
}
