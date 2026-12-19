use std::{
    io::Read,
    process::{Command, Stdio},
    time::Duration,
};
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("check-access") => {
            assert!(
                std::env::current_dir()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("probe057-")
            );
            for path in ["sample", "inventory.db"] {
                let _handle = std::fs::OpenOptions::new().write(true).open(path).unwrap();
            }
        }
        Some("receipt") => {
            use std::{fs::OpenOptions, io::Write};
            assert!(
                std::env::current_dir()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("probe057-")
            );
            let write = |name, bytes: &[u8]| {
                let mut file = OpenOptions::new()
                    .append(true)
                    .create_new(true)
                    .open(name)
                    .unwrap();
                file.write_all(bytes).unwrap();
                file.sync_all().unwrap();
            };
            write("starts", b"x");
            println!("ready");
            let mut b = [0];
            if std::io::stdin().read_exact(&mut b).is_ok() && b == *b"1" {
                write("effect", b"once");
                println!("{}", serde_json::json!({"type":"turn.completed"}));
            }
        }
        Some("parent") => {
            let mut b = [0];
            if std::io::stdin().read_exact(&mut b).is_err() || b[0] != 1 {
                return;
            }
            let mut child = Command::new(std::env::current_exe().unwrap())
                .arg("leaf")
                .stdin(Stdio::null())
                .spawn()
                .unwrap();
            let _ = child.wait();
        }
        Some("leaf") => std::thread::sleep(Duration::from_secs(30)),
        _ => std::process::exit(2),
    }
}
