fn main() {
    if let Err(e) = witchup_core::mft::main_entry() {
        eprintln!("MFT unavailable: {e}");
        let code = e
            .downcast_ref::<std::io::Error>()
            .and_then(|v| v.raw_os_error())
            .unwrap_or_else(|| match e.to_string().as_str() {
                "declined" => 10001,
                "wrong server" => 10002,
                "unexpected host" => 10003,
                "invalid request" => 10004,
                "invalid layout response" => 10005,
                "empty layout" => 10006,
                "layout budget exceeded" => 10007,
                _ => 10000,
            });
        std::process::exit(code)
    }
}
