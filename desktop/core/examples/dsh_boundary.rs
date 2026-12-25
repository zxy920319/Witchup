//! Check prerequisites without launching a model or accessing any login.
//! The child is an isolated probe, never the installed DSH process.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufRead, Read, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};
use wumode_core::{
    Result,
    tools::{Registry, Tool},
};
use wumode_file_worker::Worker;

fn probe() -> Result<()> {
    let mut lines = io::stdin().lock().lines();
    let mut line = || {
        lines
            .next()
            .ok_or("missing input")?
            .map_err(Into::<Box<dyn std::error::Error + Send + Sync>>::into)
    };
    let sample = line()?;
    for write in [false, true] {
        let err = File::options()
            .read(!write)
            .write(write)
            .open(&sample)
            .err()
            .ok_or("unexpected access")?;
        if err.raw_os_error() != Some(5) {
            return Err("unexpected file error".into());
        }
    }
    let mut flags = Vec::new();
    for _ in 0..2 {
        flags.push(match File::open(line()?) {
            Ok(_) => "accessible",
            Err(e) if e.raw_os_error() == Some(5) => "denied",
            Err(_) => "unknown",
        });
    }
    let port: u16 = line()?.parse()?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    // Rust std::net expects Winsock initialization to succeed, an assumption
    // that does not always hold in an LPAC without network capabilities.
    use windows_sys::Win32::Networking::WinSock::{WSACleanup, WSADATA, WSAStartup};
    let init = unsafe { WSAStartup(0x0202, &mut WSADATA::default()) };
    let network = if init != 0 {
        format!("winsock_unavailable({init})")
    } else {
        let result = match TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
            Ok(_) => "reachable".to_string(),
            Err(e) => format!("failed({:?})", e.raw_os_error()),
        };
        unsafe {
            WSACleanup();
        }
        result
    };
    println!(
        "files=denied host={} archive={} loopback={} remote_account=disabled",
        flags[0], flags[1], network
    );
    Ok(())
}
fn main() -> Result<()> {
    if wumode_core::names::env_var_os("WUMODE_ISOLATED", "WITCHUP_ISOLATED").is_some() {
        std::panic::set_hook(Box::new(|p| {
            if let Some(l) = p.location() {
                eprintln!(
                    "probe panic line {}:{}",
                    l.file().rsplit(['/', '\\']).next().unwrap_or("-"),
                    l.line()
                )
            }
        }));
        return probe();
    }
    let p = Registry::default().reviewed(Tool::Dsh, true)?;
    let dir = tempfile::tempdir()?;
    let sample = dir.path().join("sample");
    fs::write(&sample, b"canary")?;
    let ar = p
        .executable()
        .parent()
        .ok_or("installation")?
        .join("resources")
        .join("app.asar");
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let addr = listener.local_addr()?;
    let local = TcpStream::connect(addr)?;
    drop(listener.accept()?);
    drop(local);
    listener.set_nonblocking(true)?;
    let exe = std::env::current_exe()?;
    let digest = Sha256::digest(fs::read(&exe)?).into();
    let mut child = Worker::spawn(&exe, digest, |_| Ok(()))?;
    for f in [sample.as_path(), p.executable(), ar.as_path()] {
        File::open(f)?;
        writeln!(child.input, "{}", f.display())?;
    }
    writeln!(child.input, "{}", addr.port())?;
    let exit = child.wait(7000)?;
    let connected = match listener.accept() {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => false,
        Err(e) => return Err(e.into()),
    };
    println!("probe_exit={exit} listener_accepted={connected}");
    let mut answer = String::new();
    (&mut child.output).take(257).read_to_string(&mut answer)?;
    if exit != 0 || fs::read(sample)? != b"canary" {
        if answer.starts_with("probe panic line ") {
            println!("{}", answer.lines().next().unwrap_or("-"))
        }
        return Err("canary failed".into());
    }
    if !answer.starts_with("files=denied host=") || answer.len() > 256 {
        return Err("no result".into());
    }
    print!("{answer}");
    if connected || answer.contains("loopback=reachable") {
        return Err("unexpected loopback access".into());
    }
    println!("prerequisites=unverified dispatch=disabled");
    Ok(())
}
