//! Fixed native profiles. Never run a wrapper or inherit the parent's PATH.
use super::{
    Tool,
    package::{Package, Pins},
    process::{Output, Run, environment},
};
use crate::Result;
use std::time::Duration;

struct Workspace {
    _pins: Pins,
    dir: tempfile::TempDir,
}
impl Workspace {
    fn new() -> Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("witchup round ")
            .tempdir()?;
        let mut pins = Pins::default();
        for name in ["work", "home", "temp", "cli"] {
            let path = dir.path().join(name);
            std::fs::create_dir(&path)?;
            pins.dir(&path)?;
        }
        Ok(Self { _pins: pins, dir })
    }
    fn probe(&self, p: &Package, args: &[&str]) -> Result<Output> {
        let root = self.dir.path();
        let mut env = environment(&root.join("home"))?;
        for k in ["TMP", "TEMP"] {
            env.insert(
                k.into(),
                root.join("temp")
                    .to_str()
                    .ok_or("temporary directory")?
                    .into(),
            );
        }
        let mut argv = Vec::new();
        let cli = match p.tool() {
            Tool::Codex => "CODEX_HOME",
            Tool::Dsh => {
                argv.extend([
                    "--expose-internals",
                    p.script().and_then(|v| v.to_str()).ok_or("entry")?,
                ]);
                env.insert("ELECTRON_RUN_AS_NODE".into(), "1".into());
                "DSH_HOME"
            }
            _ => return Err("unsupported".into()),
        };
        env.insert(
            cli.into(),
            root.join("cli").to_str().ok_or("profile")?.into(),
        );
        argv.extend_from_slice(args);
        Run {
            image: p.executable(),
            env,
            args: &argv,
            input: b"",
            cwd: &root.join("work"),
            timeout: Duration::from_secs(25),
        }
        .execute(|_| p.recheck(), || true)
    }
}
#[derive(Debug)]
pub struct Capability {
    pub version: bool,
    pub json: bool,
    pub permission_flag: bool,
    pub policy_flag: bool,
    pub flags_exit: u32,
    pub diagnostic_bytes: usize,
}
/// These are advertised switches only and do not authorize a turn.
pub fn inspect(p: &Package) -> Result<Capability> {
    let w = Workspace::new()?;
    let (version, sub, permission, policy) = match p.tool() {
        Tool::Codex => ("0.175.0", "exec", "--sandbox", "--ignore-user-config"),
        Tool::Dsh => (
            "0.3.0-rc.2",
            "headless",
            "--permission-mode",
            "--approval-policy",
        ),
        _ => return Err("unsupported".into()),
    };
    let v = w.probe(p, &["--version"])?;
    let help = w.probe(p, &[sub, "--help"])?;
    let text = std::str::from_utf8(&help.stdout)?;
    Ok(Capability {
        version: v.code == 0
            && std::str::from_utf8(&v.stdout)?
                .split_whitespace()
                .any(|s| s == version),
        json: help.code == 0 && text.contains("--json"),
        permission_flag: help.code == 0 && text.contains(permission),
        policy_flag: help.code == 0 && text.contains(policy),
        flags_exit: help.code,
        diagnostic_bytes: help.diagnostics + v.diagnostics,
    })
}

pub use super::process::Diagnostic;
/// Called only from the native test host. The child is this host again,
/// in its fixed canary mode. No command, test path or args come from IPC.
pub fn readonly_probe(p: &Package) -> Result<(u32, Diagnostic, bool)> {
    if p.tool() != Tool::Codex {
        return Err("no sandbox probe".into());
    }
    let exe = std::env::current_exe()?;
    if exe.file_name() != Some(std::ffi::OsStr::new("profiles.exe")) {
        return Err("probe requires test host".into());
    }
    let w = Workspace::new()?;
    let file = w.dir.path().join(r"work\read-only.probe");
    std::fs::write(&file, b"disposable")?;
    let out = w.probe(
        p,
        &[
            "sandbox",
            "-c",
            "sandbox_mode='read-only'",
            "--",
            exe.to_str().ok_or("path")?,
            "--canary",
        ],
    )?;
    Ok((
        out.code,
        out.diagnostic,
        out.code == 0
            && out.stdout.trim_ascii() == b"CANARY_DENIED"
            && std::fs::read(file)? == b"disposable",
    ))
}
