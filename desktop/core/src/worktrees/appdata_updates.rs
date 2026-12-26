//! electron-updater: the root installer is the differential-update base.
//! Only the independent pending copy of a completed installation is disposable.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::os::windows::ffi::OsStrExt;

fn version(path: &Path) -> crate::Result<[u32; 4]> {
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // Read the fixed resource only. Never load or execute a candidate.
    unsafe {
        let n = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
        if n == 0 || n > 4 * 1024 * 1024 {
            return Err("没有可核验的程序版本".into());
        }
        let mut buf = vec![0u8; n as usize];
        let mut ptr = std::ptr::null_mut();
        let mut len = 0;
        if GetFileVersionInfoW(path.as_ptr(), 0, n, buf.as_mut_ptr().cast()) == 0
            || VerQueryValueW(
                buf.as_ptr().cast(),
                windows_sys::w!("\\"),
                &mut ptr,
                &mut len,
            ) == 0
            || ptr.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return Err("无法验证程序版本".into());
        }
        let info = ptr.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        if info.dwSignature != 0xfeef04bd
            || info.dwProductVersionMS == 0 && info.dwProductVersionLS == 0
        {
            return Err("版本信息不完整".into());
        }
        Ok([
            info.dwProductVersionMS >> 16,
            info.dwProductVersionMS & 65535,
            info.dwProductVersionLS >> 16,
            info.dwProductVersionLS & 65535,
        ])
    }
}
fn digest(mut f: &File) -> crate::Result<String> {
    f.rewind()?;
    let mut h = sha2::Sha512::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(STANDARD.encode(h.finalize()))
}

fn configured(config: &[u8], cache: &str) -> bool {
    let Ok(yml) = std::str::from_utf8(config) else {
        return false;
    };
    let mut names = yml
        .lines()
        .filter_map(|s| s.strip_prefix("updaterCacheDirName:"))
        .map(|s| s.trim().trim_matches(['\'', '"']));
    names.next() == Some(cache) && names.next().is_none()
}
fn installed(local: &Path, cache: &str) -> crate::Result<PathBuf> {
    let mut apps = Vec::new();
    let mut roots = vec![local.join("Programs")];
    if let Some(dir) = env::var_os("ProgramFiles") {
        roots.push(dir.into());
    }
    for root in roots {
        for app in children(&root) {
            let config = app.join("resources/app-update.yml");
            if !config.is_file() {
                continue;
            }
            let mut pins = Plan::default();
            if pins
                .retain(&config)
                .and_then(|f| read_bytes(f, 65536))
                .is_ok_and(|b| configured(&b, cache))
            {
                apps.push(app)
            }
        }
    }
    if apps.len() != 1 {
        return Err("未找到唯一匹配的已安装应用，保留更新包".into());
    }
    Ok(apps.remove(0))
}

pub(super) fn collect(
    plan: &mut Plan,
    local: &Path,
    pending: &Path,
    commit: bool,
) -> crate::Result<()> {
    let root = pending.parent().ok_or("更新目录未知")?;
    let app = installed(local, name(root))?;
    let exe = app.join(format!("{}.exe", name(&app)));
    collect_installed(plan, pending, &exe, commit, version)
}

fn collect_installed(
    plan: &mut Plan,
    pending: &Path,
    exe: &Path,
    commit: bool,
    get_version: impl Fn(&Path) -> crate::Result<[u32; 4]>,
) -> crate::Result<()> {
    let root = pending.parent().ok_or("目录失效")?;
    let base = root.join("installer.exe");
    let config = exe
        .parent()
        .ok_or("程序目录失效")?
        .join("resources/app-update.yml");
    let yml = read_bytes(plan.retain(&config)?, 65536)?;
    if !configured(&yml, name(root)) {
        return Err("更新入口已改变".into());
    }
    let app_id = unique_id(plan.retain(exe)?)?;
    let current = get_version(exe)?;
    let base_file = plan.retain(&base)?.try_clone()?;
    let base_id = unique_id(&base_file)?;
    if current != get_version(&base)? {
        return Err("已安装版本和差分更新基准不一致".into());
    }
    let metadata = pending.join("update-info.json");
    plan.bind(&metadata, commit, false)?;
    let meta: Value = serde_json::from_slice(&read_bytes(&plan.handles[0], 65536)?)?;
    let filename = meta["fileName"].as_str().ok_or("缺少待安装包名")?;
    if !filename.to_ascii_lowercase().ends_with(".exe")
        || filename.contains(['/', '\\', ':'])
        || filename.trim() != filename
        || filename.chars().any(char::is_control)
    {
        return Err("待安装文件名异常".into());
    }
    let package = pending.join(filename);
    let block = pending.join("current.blockmap");
    for e in fs::read_dir(pending)? {
        let path = e?.path();
        if path != metadata && path != package && path != block {
            return Err("存在未完成的下载或其他文件".into());
        }
    }
    plan.bind(&package, commit, true)?;
    if current != get_version(&package)?
        || base_file.metadata()?.len() != plan.handles[1].metadata()?.len()
    {
        return Err("存在待安装的其他版本，已保留".into());
    }
    let sha = digest(&plan.handles[1])?;
    if meta["sha512"] != sha || digest(&base_file)? != sha {
        return Err("待安装包与已安装的更新副本不一致".into());
    }
    if block.try_exists()? {
        plan.bind(&block, commit, false)?;
        if checksum(&plan.handles[2])? != checksum(plan.retain(&root.join("current.blockmap"))?)? {
            return Err("差分下载信息有变化".into());
        }
    }
    for h in &plan.handles {
        unique_id(h)?;
    }
    // The manifest is removed last and the updater base is never selected.
    plan.handles.rotate_left(1);
    plan.detail = format!(
        "{} 已安装 {}.{}.{}.{} · 移除已完成的重复下载 {}，保留差分更新基准和更新入口",
        name(exe),
        current[0],
        current[1],
        current[2],
        current[3],
        filename
    );
    plan.evidence = json!([exe, app_id, base_id, current, sha, hash(&json!(yml))]);
    Ok(())
}

pub(super) fn verify(evidence: &Value, dir: &Path) -> crate::Result<()> {
    let exe = Path::new(evidence[0].as_str().ok_or("程序路径失效")?);
    let root = dir.parent().ok_or("更新目录失效")?;
    let config = exe
        .parent()
        .ok_or("程序目录失效")?
        .join("resources/app-update.yml");
    if json!(key(exe)?) != evidence[1]
        || json!(key(&root.join("installer.exe"))?) != evidence[2]
        || !configured(
            &read_bytes(&crate::scan::open(&config, false)?, 65536)?,
            name(root),
        )
    {
        return Err("安装或更新入口发生变化".into());
    }
    Ok(())
}

#[test]
fn appdata_updates_require_completed_same_version_and_hash() -> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let local = real(tmp.path())?;
    let app = local.join("Programs/App");
    let cfg = app.join("resources/app-update.yml");
    let exe = app.join("App.exe");
    let root = local.join("sample-updater");
    let base = root.join("installer.exe");
    let dir = root.join("pending");
    let pkg = dir.join("setup.exe");
    let meta = dir.join("update-info.json");
    fs::create_dir_all(cfg.parent().unwrap())?;
    fs::create_dir_all(&dir)?;
    fs::write(&cfg, "updaterCacheDirName: 'sample-updater'\n")?;
    fs::write(&exe, b"installed")?;
    fs::write(&base, vec![42; 8192])?;
    fs::copy(&base, &pkg)?;
    let sha = digest(&File::open(&base)?)?;
    let manifest = |file: &str| fs::write(&meta, json!({"fileName":file,"sha512":sha}).to_string());
    let t = Target {
        kind: Type::Update,
        path: dir.clone(),
    };
    let run = |commit, newer| -> crate::Result<Plan> {
        let mut p = Plan::default();
        p.pin(&dir)?;
        collect_installed(&mut p, &dir, &exe, commit, |path| {
            Ok([1, 0, if newer && path == pkg { 2 } else { 1 }, 0])
        })?;
        p.account()?;
        Ok(p)
    };
    manifest("../setup.exe")?;
    assert!(run(true, false).is_err());
    manifest("setup.exe")?;
    assert!(run(true, true).is_err());
    fs::write(&pkg, vec![19; 8192])?;
    assert!(run(true, false).is_err());
    fs::copy(&base, &pkg)?;
    fs::write(dir.join("temp-download"), b"busy")?;
    assert!(run(true, false).is_err());
    fs::remove_file(dir.join("temp-download"))?;
    let lock = File::options().read(true).share_mode(0).open(&pkg)?;
    assert!(run(true, false).is_err());
    drop(lock);
    let expected = run(false, false)?.row(&t);
    fs::write(&cfg, "updaterCacheDirName: other-updater\n")?;
    assert!(run(true, false).is_err());
    fs::write(&cfg, "updaterCacheDirName: 'sample-updater'\n")?;
    let plan = run(true, false)?;
    assert_eq!(expected, plan.row(&t));
    apply(&t, plan, &|| true)?;
    assert!(exe.exists() && base.exists() && cfg.exists() && !pkg.exists() && !meta.exists());
    assert_eq!(digest(&File::open(base)?)?, sha);
    Ok(())
}
