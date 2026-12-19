use witchup_core::tools::{Tool, package::Package};
fn main() {
    for t in [Tool::Codex, Tool::Dsh] {
        match Package::verify(t) {
            Ok(p) => println!(
                "{t:?} pinned={} signature=ok dispatch=disabled",
                p.pinned_files()
            ),
            Err(e) => println!("{t:?} refused {e}"),
        }
    }
}
