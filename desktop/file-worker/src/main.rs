fn main() {
    if std::env::args_os().skip(1).eq(["--version"]) {
        println!(
            "wumode-file-worker {} {}",
            env!("CARGO_PKG_VERSION"),
            std::str::from_utf8(wumode_file_worker::MAGIC).unwrap()
        );
        return;
    }
    if std::env::var_os("WUMODE_ISOLATED")
        .or_else(|| std::env::var_os("WITCHUP_ISOLATED"))
        .is_none()
        || wumode_file_worker::serve().is_err()
    {
        std::process::exit(2)
    }
}
