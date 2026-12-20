use witchup_core::tools::{Tool, package::Package};
fn main() {
    let mut failed = false;
    for t in [Tool::Codex, Tool::Dsh] {
        match Package::verify(t) {
            Ok(p) => println!(
                "{t:?} pinned={} signature=ok dispatch=disabled",
                p.pinned_files()
            ),
            Err(e) => {
                failed = true;
                println!("{t:?} refused {e}")
            }
        }
    }
    if failed {
        std::process::exit(1)
    }
}
