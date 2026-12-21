use super::*;
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
#[derive(serde::Serialize)]
pub struct Receipt {
    pub code: Option<i32>,
    pub before: u64,
    pub after: Option<u64>,
}

fn program(kind: Kind, home: &Path) -> Result<PathBuf> {
    let path = match kind {
        Kind::Pnpm => pnpm_program(home)?,
        Kind::Npm => PathBuf::from(r"C:\Program Files\nodejs\node.exe"),
        Kind::Uv => home.join(r".local\bin\uv.exe"),
        Kind::Pip => (11..=14)
            .rev()
            .flat_map(|n| {
                [
                    home.join(format!(r"AppData\Local\Programs\Python\Python3{n}")),
                    PathBuf::from(format!(r"C:\Python3{n}")),
                    PathBuf::from(format!(r"C:\Program Files\Python3{n}")),
                ]
            })
            .find(|p| {
                p.join("python.exe").is_file()
                    && p.join(r"Lib\site-packages\pip\__main__.py").is_file()
            })
            .ok_or("no pip")?
            .join("python.exe"),
    };
    Ok(path)
}

pub fn apply(
    kind: Kind,
    image: &Image,
    live: impl Fn() -> bool,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<Option<Receipt>> {
    if std::env::var_os(kind.override_key()).is_some() {
        return Err("redirected".into());
    }
    let home = crate::tools::package::profile()?;
    let root = home.join(r"AppData\Local").join(kind.location());
    execute(kind, &home, &root, image, live, confirm)
}

fn complete(p: &Preview) -> bool {
    !p.truncated && !p.unavailable && p.skipped == 0
}

fn execute(
    kind: Kind,
    home: &Path,
    root: &Path,
    image: &Image,
    live: impl Fn() -> bool,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<Option<Receipt>> {
    let grant = Grant::local(root, &[], false)?;
    let before = measure(&grant, image, &live)?;
    if !complete(&before) {
        return Err("incomplete preview".into());
    }
    let exe = program(kind, home)?;
    let mut pins = local_directory(exe.parent().ok_or("missing directory")?)?;
    pins.push(open(&exe, false)?);
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let mut cmd = Command::new(&exe);
    cmd.env_clear()
        .current_dir(dir)
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for key in ["SYSTEMROOT", "WINDIR"] {
        cmd.env(key, std::env::var_os(key).ok_or("missing Windows")?);
    }
    for key in [
        "USERPROFILE",
        "HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
    ] {
        cmd.env(key, dir);
    }
    let action = match kind {
        Kind::Pnpm => {
            cmd.env("npm_config_ignore_scripts", "true")
                .env("npm_config_offline", "true")
                .env("npm_config_manage_package_manager_versions", "false")
                .arg("--store-dir")
                .arg(root)
                .args(["store", "prune"]);
            "pnpm store prune · 清理未引用的包"
        }
        Kind::Pip => {
            cmd.env("PIP_CONFIG_FILE", "nul")
                .args([
                    "-I",
                    "-B",
                    "-m",
                    "pip",
                    "--isolated",
                    "--disable-pip-version-check",
                    "--cache-dir",
                ])
                .arg(root)
                .args(["cache", "purge"]);
            "pip cache purge · 清空下载和构建缓存"
        }
        Kind::Uv => {
            cmd.args(["--no-config", "--offline", "--cache-dir"])
                .arg(root)
                .args(["cache", "prune"]);
            "uv cache prune · 删除未使用条目"
        }
        Kind::Npm => {
            let cli = exe.with_file_name(r"node_modules\npm\bin\npm-cli.js");
            pins.extend(local_directory(cli.parent().ok_or("missing cli")?)?);
            pins.push(open(&cli, false)?);
            File::create_new(dir.join("empty"))?;
            cmd.arg(cli)
                .args([
                    "--offline",
                    "--ignore-scripts",
                    "--no-update-notifier",
                    "--logs-max=0",
                    "--cache",
                ])
                .arg(root)
                .arg("--userconfig")
                .arg(dir.join("empty"))
                .arg("--globalconfig")
                .arg(dir.join("global"))
                .args(["cache", "verify"]);
            "npm cache verify · 校验并回收无用缓存"
        }
    };
    let prompt = format!(
        "{action}\n{}\n工具 {}\n共 {} 个文件，{} 字节。使用当前账号运行本机工具，删除无法撤销，后续可能需要重新下载。请先关闭其他包管理任务。确认执行？",
        root.display(),
        exe.display(),
        before.files,
        before.bytes
    );
    if !live() || !confirm(&prompt) || !live() {
        return Ok(None);
    }
    let now = measure(&grant, image, &live)?;
    if !complete(&now) || now.files != before.files || now.bytes != before.bytes || !live() {
        return Err("changed".into());
    }
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if live() && start.elapsed() < Duration::from_secs(60) => {
                std::thread::sleep(Duration::from_millis(80))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let after = measure(&grant, image, &live)
        .ok()
        .filter(complete)
        .map(|p| p.bytes);
    Ok(Some(Receipt {
        code,
        before: before.bytes,
        after,
    }))
}

#[cfg(test)]
#[test]
#[ignore = "uses installed tools and disposable caches only"]
fn temporary_caches() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug/WuMode-File-Worker.exe")
        .canonicalize()?;
    let image = Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let home = crate::tools::package::profile()?;
    for kind in [Kind::Pip, Kind::Uv, Kind::Npm] {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("cache");
        let wheels = root.join("wheels/sample");
        fs::create_dir_all(&wheels)?;
        let wheel = wheels.join("demo-1-py3-none-any.whl");
        fs::write(&wheel, [0; 5120])?;
        let outside = dir.path().join("outside");
        fs::write(&outside, "keep")?;
        let run = |allow| execute(kind, &home, &root, &image, || true, |_| allow);
        assert!(run(false)?.is_none() && wheel.exists());
        let r = run(true)?.unwrap();
        println!(
            "{} {:?} {} {:?}",
            kind.location(),
            r.code,
            r.before,
            r.after
        );
        assert_eq!(r.code, Some(0));
        assert!(r.after.is_some());
        if matches!(kind, Kind::Pip) {
            assert!(!wheel.exists())
        }
        assert_eq!(fs::read(outside)?, b"keep");
    }
    Ok(())
}
