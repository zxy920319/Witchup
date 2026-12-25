//! Opt-in desktop smoke binary. Only synthetic directories, with a bounded lifetime.
use super::*;
use std::{
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
pub static READY: AtomicBool = AtomicBool::new(false);
pub static TRAY_TEST: AtomicBool = AtomicBool::new(false);
pub const TRAY_OK: i32 = 114;
include!(concat!(env!("OUT_DIR"), "/fault.rs"));
pub static LIVE_ID: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
pub static INTERRUPTED_ID: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
pub static RESULT_ID: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
fn until(test: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(12) {
        if test() {
            return true;
        }
        thread::sleep(Duration::from_millis(50))
    }
    false
}
pub fn directory(tmp: &tempfile::TempDir) -> wumode_core::Result<std::path::PathBuf> {
    let Ok(id) = wumode_core::names::env_var("WUMODE_TEST_REOPEN", "WITCHUP_TEST_REOPEN") else {
        return Ok(tmp.path().join("state"));
    };
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid smoke scope".into());
    }
    let dir = std::env::temp_dir().join(format!("witchup-smoke-{id}"));
    if std::env::args_os().any(|a| a == "--desktop-proposal") {
        std::fs::create_dir(&dir)?;
    } else if !std::env::args_os().any(|a| a == "--restore-test" || a == "--backup-review-smoke")
        || !dir.join("wumode.db").is_file()
    {
        return Err("missing smoke database".into());
    }
    if std::fs::symlink_metadata(&dir)?.file_type().is_symlink() {
        return Err("redirected smoke root".into());
    }
    Ok(dir)
}
pub fn start(app: AppHandle, tmp: tempfile::TempDir) {
    thread::spawn(move || {
        let monitor = std::env::args().any(|a| {
            matches!(
                a.as_str(),
                "--tray-lifetime" | "--fault" | "--monitor-smoke"
            )
        });
        let code = if monitor {
            monitor_exercise(&app, &tmp)
        } else {
            exercise(&app, &tmp)
        }
        .unwrap_or(79);
        drop(tmp);
        if code == 0 && (TRAY_TEST.load(Ordering::Acquire) || std::env::args_os().len() == 1) {
            tray_action(&app, "exit");
        } else {
            app.exit(code);
        }
    });
}
fn monitor_exercise(app: &AppHandle, tmp: &tempfile::TempDir) -> wumode_core::Result<i32> {
    if std::env::args().any(|a| a == "--second") {
        return Ok(71);
    }
    if !until(|| READY.load(Ordering::Acquire)) {
        return Ok(72);
    }
    let Some(w) = app.get_webview_window("main") else {
        return Ok(73);
    };
    let state = app.state::<Arc<Desktop>>();
    if std::env::args_os().skip(1).eq(["--desktop-batch"]) {
        // Read-only exercise. Never click dispatch, approval or handoff.
        w.eval("document.querySelector('[data-tasks]')?.click()")?;
        if !until(|| {
            let _=w.eval("var checkButton=document.querySelector('.queue article button'); if(checkButton && checkButton.textContent.trim()==='核对依赖'){checkButton.click();location.hash='checking-batch'}");
            w.url()
                .is_ok_and(|s| s.fragment() == Some("checking-batch"))
        }) {
            return Ok(103);
        }
        let script = if wumode_core::names::env_var("WUMODE_TEST_WINDOW", "WITCHUP_TEST_WINDOW").as_deref() == Ok("stale") {
            "if(document.querySelector('.queue article')?.textContent.includes('无法确认依赖') && document.querySelector('[data-batch-start]')?.disabled)location.hash='batch-result'"
        } else {
            "if(document.querySelector('.queue article')?.textContent.includes('依赖已核对') && document.querySelector('[data-batch-start]')?.disabled===false)location.hash='batch-result'"
        };
        return Ok(
            if until(|| {
                let _ = w.eval(script);
                w.url().is_ok_and(|s| s.fragment() == Some("batch-result"))
            }) {
                0
            } else {
                104
            },
        );
    }
    if std::env::args_os().any(|a| a == "--restore-test") {
        let saved =
            wumode_core::tools::proposal::latest(&state.dir, None)?.ok_or("missing answer")?;
        if saved.pending
            || !saved.answer.contains("Orchid")
            || !saved.answer.contains("Cedar")
            || !saved.answer.contains('\n')
        {
            return Ok(91);
        }
        w.eval("document.querySelector('[data-tasks]')?.click()")?;
        if !until(|| {
            let _=w.eval("var btn=document.querySelector('[data-open-answer]'); if(btn){btn.click();location.hash='selected-task'}");
            w.url().is_ok_and(|s| s.fragment() == Some("selected-task"))
        }) {
            return Ok(93);
        }
        return Ok(
            if until(|| {
                let _=w.eval("var elSaved = document.querySelector('[data-restored]'); if(elSaved?.textContent.includes('Orchid') && elSaved.textContent.includes('Cedar')) location.hash='verified-local-answer'");
                w.url()
                    .is_ok_and(|s| s.fragment() == Some("verified-local-answer"))
            }) {
                0
            } else {
                92
            },
        );
    }
    if std::env::args_os().any(|a| a == "--desktop-schedule") {
        if wumode_core::names::env_var("WUMODE_TEST_WINDOW", "WITCHUP_TEST_WINDOW").as_deref() != Ok("decline") {
            return Ok(96);
        }
        w.eval("document.querySelector('[data-tasks]')?.click()")?;
        if !until(|| {
            let _ = w.eval("document.querySelector('[data-dispatch]')?.click()");
            state.job.lock().unwrap().card.is_some()
        }) {
            return Ok(97);
        }
        return proposal_test(&w, &state);
    }
    if std::env::args_os().any(|a| a == "--desktop-proposal") {
        return proposal_test(&w, &state);
    }
    let expected = if std::env::args_os().any(|a| a == "--expect-mismatch") {
        Some(Observation::Mismatch)
    } else if std::env::args_os().any(|a| a == "--expect-unavailable") {
        Some(Observation::Unavailable)
    } else if std::env::args_os().any(|a| a == "--check-active") {
        Some(Observation::Matched)
    } else {
        None
    };
    if state.job.lock().unwrap().startup_check != expected {
        return Ok(82);
    }
    if state.job.lock().unwrap().pairing.is_some() != (expected == Some(Observation::Matched)) {
        return Ok(120);
    }
    if std::env::args_os().any(|a| a == "--recheck") {
        let sequence = state.job.lock().unwrap().sequence;
        if !until(|| {
            let _ = w.eval(
                r#"
            if (!document.querySelector('main[aria-labelledby=access-title]')) document.querySelector('[data-access]')?.click();
            else if (document.querySelector('.settings-tabs button:last-child')?.getAttribute('aria-pressed') !== 'true')
                document.querySelector('.settings-tabs button:last-child')?.click();
            else if (document.querySelector('[data-recheck]')?.closest('details:not([open])'))
                document.querySelector('[data-recheck]').closest('details').querySelector('summary').click();
            else if (!document.body.dataset.rechecked && document.querySelector('[data-recheck]') &&
                     ((document.querySelectorAll('main[aria-labelledby=access-title] code').length === 3 &&
                       document.querySelector('main[aria-labelledby=access-title] code')?.textContent.startsWith('https://')) ||
                      document.querySelector('main[aria-labelledby=access-title]').textContent.includes('绑定冲突'))) {
               document.body.dataset.rechecked='yes';
               document.querySelector('[data-recheck]').click();
            }
            "#,
            );
            let job = state.job.lock().unwrap();
            job.sequence >= sequence + 2
                && job.startup_check == expected
                && job.pairing.is_some() == (expected == Some(Observation::Matched))
        }) {
            return Ok(121);
        }
        if expected == Some(Observation::Matched) {
            let before = state.job.lock().unwrap().sequence;
            w.eval("window.dispatchEvent(new Event('offline'))")?;
            if !until(|| {
                let job = state.job.lock().unwrap();
                job.sequence > before
                    && job.startup_check == Some(Observation::Unavailable)
                    && job.pairing.is_none()
            }) {
                return Ok(122);
            }
            if !until(|| {
                let _ = w.eval(
                    r#"
                if (!document.body.dataset.reconnected &&
                    document.querySelector('main[aria-labelledby=access-title]')?.textContent.includes('当前离线') &&
                    !document.querySelector('main[aria-labelledby=access-title] code')) {
                    document.body.dataset.reconnected='yes';
                    window.dispatchEvent(new Event('online'));
                }"#,
                );
                let job = state.job.lock().unwrap();
                job.sequence >= before + 4 && job.startup_check == expected && job.pairing.is_some()
            }) {
                return Ok(123);
            }
        }
        w.eval(
            "document.querySelector('main[aria-labelledby=access-title] [aria-label=关闭设置]')?.click()",
        )?;
    }
    if app.tray_by_id("wumode").is_none() {
        return Ok(74);
    }
    // A lost start reply cannot turn into a tray subscription.
    let pending = state
        .monitor
        .lock()
        .unwrap()
        .reserve(Default::default())
        .ok_or("reservation")?;
    sample_hidden(&state);
    if state.background.lock().unwrap().is_some()
        || revoke_local(&state, Some(pending)).is_err()
        || state.monitor.lock().unwrap().confirm_read(pending)
    {
        return Ok(131);
    }
    let generation = state.monitor.lock().unwrap().start();
    if state.monitor.lock().unwrap().read(generation).is_none() {
        return Ok(80);
    }
    // Give the operator a stable frame on each side of the tray transition.
    let visual = wumode_core::names::env_var_os("WUMODE_VISUAL_SMOKE", "WITCHUP_VISUAL_SMOKE").is_some();
    if visual {
        thread::sleep(Duration::from_secs(3));
    }
    let hidden_at = Instant::now();
    w.close()?;
    if !until(|| matches!(w.is_visible(), Ok(false))) {
        return Ok(75);
    }
    // Inspect the buffer without triggering a foreground sample.
    if !until(|| {
        state
            .monitor
            .lock()
            .unwrap()
            .history(generation)
            .is_some_and(|samples| samples.len() >= 2)
    }) {
        return Ok(81);
    }
    // Measure cadence with a monotonic clock, even across a system time adjustment.
    let samples = state
        .monitor
        .lock()
        .unwrap()
        .history(generation)
        .ok_or("lost grant")?;
    if samples.len() != 2 || hidden_at.elapsed() < Duration::from_secs(9) {
        return Ok(102);
    }
    if samples[0].services.is_none() {
        return Ok(103);
    }
    if samples[0].volume.is_none() {
        return Ok(104);
    }
    let root = tmp.path().join("sample");
    std::fs::create_dir(&root)?;
    let vault_mode = std::env::args_os().any(|a| a == "--vault");
    if vault_mode {
        std::fs::write(root.join("visible"), b"fixture")?;
        std::fs::create_dir_all(root.join("parent/child"))?;
        std::fs::write(root.join("parent/child/file with spaces"), b"fixture")?;
    } else {
        let models = root.join("models");
        std::fs::create_dir(&models)?;
        std::fs::write(models.join("fixture.gguf"), b"fixture")?;
    }
    let private = root.join("custom-home");
    let marker = "external-marker-76934";
    for folder in [
        root.join(".CoDeX/sessions"),
        root.join(".dsh"),
        private.clone(),
    ] {
        std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join(format!("{marker}.gguf")), marker)?;
    }
    let image = Image {
        path: std::env::current_exe()?.with_file_name("WuMode-File-Worker.exe"),
        digest: PIN.ok_or("no worker")?,
    };
    let g = Grant::inventory(&root, &state.dir, &[private], true)?;
    if std::env::args_os().any(|arg| arg == "--tray-lifetime") {
        tray_action(app, "pause");
        if monitor_begin_scan(state.inner().clone(), image, g, false, |_| {}).is_ok()
            || !history(&state.dir)?.is_empty()
            || state.monitor.lock().unwrap().active() != Some(generation)
        {
            return Ok(116);
        }
        tray_action(app, "pause");
        if state.job.lock().unwrap().paused || state.background.lock().unwrap().is_none() {
            return Ok(117);
        }
        // Cancel only a synthetic inventory, while its first progress event is held.
        let grant = Grant::inventory(&root, &state.dir, &[root.join("custom-home")], false)?;
        let worker = Image {
            path: std::env::current_exe()?.with_file_name("WuMode-File-Worker.exe"),
            digest: PIN.ok_or("no worker")?,
        };
        let (seen, first) = std::sync::mpsc::sync_channel(1);
        let (resume, gate) = std::sync::mpsc::sync_channel(1);
        monitor_begin_scan(state.inner().clone(), worker, grant, false, move |_| {
            let _ = seen.try_send(());
            let _ = gate.recv_timeout(Duration::from_secs(10));
        })?;
        first.recv_timeout(Duration::from_secs(10))?;
        tray_action(app, "cancel");
        if state.job.lock().unwrap().active_scan().is_some() {
            return Ok(139);
        }
        resume.send(())?;
        if !until(|| state.job.lock().unwrap().grant.is_none())
            || state.monitor.lock().unwrap().active() != Some(generation)
        {
            return Ok(140);
        }
        tray_action(app, "open");
        if !until(|| matches!(w.is_visible(), Ok(true))) {
            return Ok(126);
        }
        if visual {
            thread::sleep(Duration::from_secs(3));
        }
        TRAY_TEST.store(true, Ordering::Release);
        return Ok(0);
    }
    let first = scan(&state.dir, &image, &g, |_| {})?;
    if first.files != (if vault_mode { 2 } else { 1 })
        || first.bytes != (if vault_mode { 14 } else { 7 })
        || first.excluded != 3
        || !wumode_core::page(&state.dir, first.id, marker, 0)?.is_empty()
    {
        return Ok(76);
    }
    if std::env::args_os().any(|arg| arg == "--fault") {
        return rebuild_during_scan(app, &w, &root, first.id);
    }
    state.job.lock().unwrap().sequence += 1;
    let mut second = Command::new(std::env::current_exe()?)
        .arg("--second")
        .spawn()?;
    if !until(|| matches!(w.is_visible(), Ok(true))) || !second.wait()?.success() {
        return Ok(77);
    }
    if app.tray_by_id("wumode").is_none()
        || wumode_core::page(&state.dir, first.id, "", 0)?.len()
            != (if vault_mode { 2 } else { 1 })
    {
        return Ok(78);
    }
    if vault_mode {
        if !until(|| {
            let _=w.eval(r#"if(!location.hash && document.querySelectorAll('.space-files tbody tr').length===2){
        document.querySelector('[data-duplicates]')?.click();location.hash='filter'
        }else if(location.hash==='#filter' && document.querySelectorAll('.space-files tbody tr').length===2 && document.querySelector('.space-files tbody')?.textContent.includes('内容重复')){
        document.querySelector('[data-folders]')?.click();location.hash='root'
        }else if(location.hash==='#root' && document.querySelector('[data-child]')?.textContent.includes('parent')){
        document.querySelector('[data-child]').click();location.hash='parent'
        }else if(location.hash==='#parent' && document.querySelector('[data-child]')?.textContent.includes('child')){
        document.querySelector('[data-child]').click();location.hash='child'
        }else if(location.hash==='#child' && !document.querySelector('[data-child]') && document.querySelector('.space tbody')?.innerText.includes('100.0%')){
        location.hash='drilled'
        }"#);
            w.url().is_ok_and(|s| s.fragment() == Some("drilled"))
        }) {
            return Ok(94);
        }
        if !backup_review_only(&w)? {
            return Ok(98);
        }
        let rows = wumode_core::page(&state.dir, first.id, "file with spaces", 0)?;
        let entry = rows.first().ok_or("missing fixture")?.entry;
        let renewed = Grant::inventory(&root, &state.dir, &[root.join("custom-home")], false)?;
        let name = root.join("parent/child/file with spaces");
        let expected = std::fs::canonicalize(&name)?;
        let other_scope = Grant::inventory(&root, &state.dir, &[], false)?;
        if other_scope
            .locate(&state.dir, first.id, entry, |_| panic!("wrong exclusions"))
            .is_ok()
        {
            return Ok(119);
        }
        renewed.locate(&state.dir, first.id, entry, |path| {
            assert_eq!(path, expected);
            Ok(())
        })?;
        std::fs::rename(&name, name.with_extension("old"))?;
        std::fs::write(&name, b"fixture")?;
        if renewed
            .locate(&state.dir, first.id, entry, |_| Ok(()))
            .is_ok()
        {
            return Ok(95);
        }
        use wumode_core::cleanup as holds;
        let folder = tmp.path().join("retention");
        std::fs::create_dir(&folder)?;
        let path = folder.join("example.tmp");
        std::fs::write(&path, b"fixture")?;
        std::fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(
                std::time::SystemTime::now() - std::time::Duration::from_secs(31 * 86400),
            )?;
        holds::add(&state.dir, &folder, "allow")?;
        let grant = Grant::local(&folder, std::slice::from_ref(&state.dir), true)?;
        let run = scan(&state.dir, &image, &grant, |_| {})?;
        let p = holds::Preview::inspect(&state.dir, &folder, run.id)?;
        let id = p.apply(&state.dir, &image, p.rows.first().ok_or("missing preview")?)?;
        w.eval("document.querySelector('[data-cleanup]')?.click()")?;
        if !until(|| {
            let _=w.eval("if(document.querySelector('main')?.textContent.includes('example.tmp') && document.querySelector('main').textContent.includes('已核验') && document.querySelector('main').textContent.includes('自动清除已关闭'))location.hash='held'");
            w.url().is_ok_and(|s| s.fragment() == Some("held"))
        }) {
            return Ok(101);
        }
        holds::restore(&state.dir, &folder, id, &image)?;
        w.eval("document.querySelector('[data-refresh-holds]')?.click()")?;
        if std::fs::read(path)? != b"fixture"
            || !until(|| {
                let _=w.eval("if(document.querySelector('main')?.textContent.includes('暂无隔离文件') && document.querySelector('main').textContent.split('已核验').length>=3)location.hash='restored'");
                w.url().is_ok_and(|s| s.fragment() == Some("restored"))
            })
        {
            return Ok(102);
        }
        return Ok(0);
    }
    if !until(|| state.background.lock().unwrap().is_none()) {
        return Ok(90);
    }
    if state.monitor.lock().unwrap().active() != Some(generation) {
        return Ok(91);
    }
    w.close()?;
    if !until(|| state.background.lock().unwrap().is_some()) {
        return Ok(93);
    }
    if revoke_local(&state, None).is_err()
        || state.background.lock().unwrap().is_some()
        || state.monitor.lock().unwrap().history(generation).is_some()
    {
        return Ok(92);
    }
    let next = state.monitor.lock().unwrap().start();
    if revoke_local(&state, Some(generation)).is_err()
        || state.monitor.lock().unwrap().active() != Some(next)
    {
        return Ok(94);
    }
    // Populate an inert, terminal card. No tool or approval is involved.
    {
        let mut job = state.job.lock().unwrap();
        job.card = Some(proposal::Card::activity_fixture());
        job.sequence += 1;
    }
    w.destroy()?;
    if !until(|| {
        app.get_webview_window("main").is_none() && state.monitor.lock().unwrap().active().is_none()
    }) {
        return Ok(95);
    }
    RESULT_ID.store(0, Ordering::Release);
    show(app);
    show(app);
    if !until(|| RESULT_ID.load(Ordering::Acquire) == first.id) {
        return Ok(96);
    }
    if app.webview_windows().len() != 1
        || app.tray_by_id("wumode").is_none()
        || history(&state.dir)?.len() != 1
        || state.monitor.lock().unwrap().active().is_some()
    {
        return Ok(97);
    }
    let restored = app
        .get_webview_window("main")
        .ok_or("lost restored window")?;
    // Test only the bundled WebView policy. Use a disposable loopback sink,
    // never a configured server, and never submit any actual page content.
    let sink = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    sink.set_nonblocking(true)?;
    restored.eval(
        r#"
        (() => {
          const origin = 'http://127.0.0.1:TEST_PORT';
          const blocked = new Set();
          const observe = e => {
            if (!e.isTrusted || e.disposition !== 'enforce' ||
                !e.blockedURI.startsWith(origin + '/')) return;
            blocked.add(e.effectiveDirective);
            if (['connect-src', 'img-src'].every(name => blocked.has(name))) {
              document.body.dataset.egressDenied = 'yes';
              document.removeEventListener('securitypolicyviolation', observe);
            }
          };
          document.addEventListener('securitypolicyviolation', observe);
          fetch(origin + '/probe', {method:'POST', credentials:'omit',
            body:'external-marker-76934'}).catch(() => {});
          new Image().src = origin + '/pixel';
        })();
        "#
        .replace("TEST_PORT", &sink.local_addr()?.port().to_string()),
    )?;
    restored.eval(
        r#"
        // Include hidden DOM nodes and attributes such as full path tooltips.
        const checkPrivacy = () => {
          if (!document.body.dataset.privateLeak && document.body.outerHTML.includes('external-marker-76934'))
            document.body.dataset.privateLeak = 'yes';
        };
        checkPrivacy();
        new MutationObserver(checkPrivacy).observe(document.body, {
          subtree:true, childList:true, characterData:true, attributes:true
        });
        const activity = document.querySelector('.proposal[data-phase=unknown] details');
        if (activity && activity.querySelectorAll('li').length === 6 &&
            document.querySelector('[data-execution]')?.textContent.includes('demo-run') &&
            !document.querySelector('.proposal').textContent.includes('fixture') &&
            !document.querySelector('.proposal button')) {
            activity.querySelector('summary')?.click();
            if (activity.open) {
                const historyButton = document.querySelector('aside [data-history]');
                historyButton.closest('details').open = true;
                historyButton.click();
            }
        }
    "#,
    )?;
    if !until(|| {
        let _ = restored.eval(r#"
          (() => {
          const current = document.querySelector('button[data-scan-row]');
          const back = document.querySelector('[data-back-history]');
          if (current && !document.body.dataset.checkedHistory) current.click();
          else if (back && document.activeElement === back && document.querySelector('td[title$="fixture.gguf"]')) {
            document.body.dataset.checkedHistory = 'yes';
            back.click();
          } else if (current && current === document.activeElement) document.querySelector('[data-monitor]')?.click();
          else document.querySelector('[data-monitor-start]')?.click();
          })();
        "#);
        state.monitor.lock().unwrap().active().is_some()
    }) {
        return Ok(98);
    }
    let sampled = || {
        let local = state.monitor.lock().unwrap();
        local
            .active()
            .and_then(|id| local.history(id))
            .is_some_and(|rows| !rows.is_empty())
    };
    if !until(sampled) {
        return Ok(99);
    }
    revoke_local(&state, None).map_err(|_| "revoke failed")?;
    // Only the channel notification produces this message. A polling fallback
    // must not make the real WebView IPC check pass.
    if !until(|| {
        let _ = restored.eval("if(document.querySelector('main [role=alert]')?.textContent.includes('本机监控已停止') && !document.querySelector('main table')) document.querySelector('[data-monitor-start]')?.click()");
        sampled()
    }) {
        return Ok(100);
    }
    let active = state
        .monitor
        .lock()
        .unwrap()
        .active()
        .ok_or("lost subscription")?;
    if end_subscription(&state, Some(generation), true).map_err(|_| "stale stop")? {
        return Ok(117);
    }
    if !until(|| {
        let _ = restored.eval(r#"
          if (!document.querySelector('main[aria-labelledby=access-title]')) document.querySelector('[data-access]')?.click();
          else if (document.querySelector('main[aria-labelledby=access-title]')?.textContent.includes('服务和监听端口'))
            document.querySelector('[data-revoke-monitor]')?.click();
        "#);
        state.monitor.lock().unwrap().active().is_none()
    }) {
        return Ok(118);
    }
    // Saving a local preference must not probe the endpoint. Use the same
    // loopback sink as the egress test, then read back and clear this slot.
    let profile = r#"
        (() => {
          const d = document.querySelector('main[aria-labelledby=access-title]');
          if (!d) return;
          const ai = d.querySelector('.settings-tabs button:nth-child(2)');
          if (ai?.getAttribute('aria-pressed') === 'false') return ai.click();
          const open = d.querySelector('[data-model-settings]');
          if (open?.getAttribute('aria-expanded') === 'false') return open.click();
          const save = d.querySelector('[data-save-profile]');
          if (!save || save.matches(':disabled')) return;
          const field = name => d.querySelector('[data-' + name + ']');
          const set = (name,value,type) => {
            field(name).value = value;
            field(name).dispatchEvent(new Event(type,{bubbles:true}));
          };
          if (!d.dataset.step) {
            set('protocol','open_ai_compatible','change');
            set('endpoint','http://127.0.0.1:TEST_PORT/v1','input');
            set('model','offline-fixture','input');
            set('credential','protected_slot','change');
            d.dataset.step='saved';
            save.click();
          } else if (d.dataset.step==='saved' && d.textContent.includes('已保存在本机')) {
            d.dataset.step='reload';
            field('read-profile').click();
          } else if (d.dataset.step==='reload' &&
              field('protocol').value==='open_ai_compatible' &&
              field('model').value==='offline-fixture' &&
              field('credential').value==='protected_slot' &&
              field('endpoint').value==='http://127.0.0.1:TEST_PORT/v1') {
            d.dataset.step='cleared';
            field('clear-profile').click();
          } else if (d.dataset.step==='cleared' && d.textContent.includes('已清除本机配置') &&
                     !field('model').value && !field('clear-profile') &&
                     d.textContent.includes('未开启本机监控') && !document.querySelector('main table')) {
            d.querySelector('dialog')?.close();d.querySelector('[aria-label=关闭设置]')?.click();
          }
        })();
    "#.replace("TEST_PORT", &sink.local_addr()?.port().to_string());
    if !until(|| {
        let _ = restored.eval(&profile);
        let _ = restored.eval("if (!document.querySelector('main[aria-labelledby=access-title]')) document.querySelector('[data-monitor-start]')?.click();");
        sampled() && state.monitor.lock().unwrap().active() != Some(active)
    }) {
        return Ok(119);
    }
    if !until(|| {
        let _ = restored.eval(
            r#"
          if (document.querySelector('[data-return]')) {
            if (document.querySelector('[data-model-filter]')?.getAttribute('aria-pressed') === 'true'
                && document.querySelector('td[title$="fixture.gguf"]')) {
              document.querySelector('[data-folders][aria-pressed=false]')?.click();
              const folder = document.querySelector('.space [data-index]');
              if (document.querySelector('.space .file')?.textContent.includes('fixture.gguf')
                  && document.querySelector('.space tbody tr')?.textContent.includes('100.0%')) {
                document.body.dataset.checkedLeaf = 'yes';
                document.querySelector('[data-up]')?.click();
              } else if (folder && !document.body.dataset.checkedLeaf) {
                folder.click();
              } else if (folder && document.activeElement === folder) {
                document.body.dataset.checkedModel = 'yes';
                document.querySelector('[data-return]').click();
              }
            }
          } else if (!document.body.dataset.checkedModel &&
                     document.querySelector('.model-status')?.textContent.includes('未连接模型服务') &&
                     document.querySelectorAll('.model-status dd').length === 3 &&
                     [...document.querySelectorAll('.model-status dd')].every(el => el.textContent.trim() === '未知')) {
            document.querySelector('[data-model-files]')?.click();
          } else if (!document.querySelector('main .timeline ol time')) {
            document.querySelector('main .service button[aria-expanded=false]')?.click();
          } else if (document.querySelector('main .tree tbody tr') &&
                     document.querySelector('main .reserve input')) {
            if (!document.body.dataset.privateLeak && document.body.dataset.egressDenied)
              document.querySelector('[data-monitor-stop]')?.click();
          } else if (document.querySelector('[data-tree]')?.textContent.includes('查看一次')) {
            document.querySelector('[data-tree]').click();
          }
        "#,
        );
        state.monitor.lock().unwrap().active().is_none()
    }) {
        return Ok(101);
    }
    if !matches!(sink.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock) {
        return Ok(124);
    }
    // Simulate a renderer lost before its pagehide IPC reaches the host.
    // No JavaScript owns this grant, so only native cleanup can clear it.
    let orphan = state.monitor.lock().unwrap().start();
    if state.monitor.lock().unwrap().read(orphan).is_none() {
        return Ok(111);
    }
    RESULT_ID.store(0, Ordering::Release);
    restored.eval("location.reload()")?;
    if !until(|| RESULT_ID.load(Ordering::Acquire) == first.id) {
        return Ok(112);
    }
    {
        let local = state.monitor.lock().unwrap();
        if local.active().is_some() || local.history(orphan).is_some() {
            return Ok(113);
        }
    }
    restored.eval("document.querySelector('[data-monitor]')?.click()")?;
    if !until(|| {
        let _=restored.eval(r#"
          if (document.querySelector('[data-monitor-start]')) {
            document.querySelectorAll('[data-performance]:checked,[data-services]:checked').forEach(box => box.click());
            document.querySelector('[data-monitor-start]').click();
          }
        "#);
        let local = state.monitor.lock().unwrap();
        local
            .active()
            .and_then(|id| local.history(id))
            .is_some_and(|rows| {
                rows.len() >= 2
                    && rows.iter().all(|row| {
                        row.services.is_none()
                            && row.performance.is_none()
                            && row.process_count.is_some()
                    })
            })
    }) {
        return Ok(118);
    }
    tray_action(app, "stop_monitor");
    Ok(0)
}

fn rebuild_during_scan(
    app: &AppHandle,
    window: &tauri::WebviewWindow,
    root: &std::path::Path,
    baseline: i64,
) -> wumode_core::Result<i32> {
    use std::sync::mpsc::sync_channel;
    let state = app.state::<Arc<Desktop>>();
    std::fs::write(root.join("second"), b"new")?;
    let image = Image {
        path: std::env::current_exe()?
            .with_file_name("examples")
            .join("truncated_worker.exe"),
        digest: FAULT_PIN.ok_or("build the truncated_worker example first")?,
    };
    let (progress, events) = sync_channel(4);
    let (resume, gate) = sync_channel(1);
    let before = state.job.lock().unwrap().sequence;
    monitor_begin_scan(
        state.inner().clone(),
        image,
        Grant::inventory(root, &state.dir, &[root.join("custom-home")], false)?,
        false,
        move |s| {
            let _ = progress.try_send((s.id, s.files));
            if s.files == 1 {
                // Hold the first good result until the new view has observed the job.
                let _ = gate.recv_timeout(Duration::from_secs(30));
            }
        },
    )?;
    let (id, files) = events.recv_timeout(Duration::from_secs(10))?;
    if id == baseline || files != 0 || events.recv_timeout(Duration::from_secs(10))? != (id, 1) {
        return Ok(105);
    }
    window.destroy()?;
    if !until(|| app.get_webview_window("main").is_none()) {
        return Ok(106);
    }
    LIVE_ID.store(0, Ordering::Release);
    RESULT_ID.store(0, Ordering::Release);
    show(app);
    show(app);
    if !until(|| LIVE_ID.load(Ordering::Acquire) == id) {
        return Ok(107);
    }
    resume.send(())?;
    if !until(|| {
        INTERRUPTED_ID.load(Ordering::Acquire) == id
            && RESULT_ID.load(Ordering::Acquire) == baseline
    }) {
        return Ok(108);
    }
    let rows = history(&state.dir)?;
    if rows.len() != 2
        || rows[0].id != id
        || rows[0].status != "interrupted"
        || rows[1].id != baseline
        || rows[1].status != "complete"
        || wumode_core::page(&state.dir, id, "", 0).is_ok()
        || wumode_core::page(&state.dir, baseline, "", 0)?.len() != 1
        || app.webview_windows().len() != 1
    {
        return Ok(109);
    }
    let job = state.job.lock().unwrap();
    // Admission, initial progress, first file, interruption. No retry or partial page.
    if job.sequence != before + 4
        || job.grant.is_some()
        || !job.failure
        || job.last.is_some()
        || events.try_recv().is_ok()
    {
        return Ok(110);
    }
    Ok(0)
}

// Only the explicitly selected disposable smoke build drives the real buttons.

fn backup_review_only(w: &tauri::WebviewWindow) -> wumode_core::Result<bool> {
    w.eval(r#"(() => {
        location.hash = 'staging';
        window.__TAURI_INTERNALS__.invoke('stage_copy').then(
          () => location.hash = 'unexpected-command',
          error => {
            if (/not found/i.test(String(error)) && !document.querySelector('[data-staging]')) {
              document.querySelector('[data-backups]')?.click();
              location.hash = 'command-removed';
            }
          }
        );
    })()"#)?;
    Ok(until(|| {
        let _ = w.eval(r#"if(location.hash === '#command-removed' &&
            document.querySelector('[data-backup-check]') &&
            !document.querySelector('[data-stage-cache], [data-stage-checkout]') &&
            !document.body.textContent.includes('选择源和目标')) location.hash='backups'"#);
        w.url().is_ok_and(|s| s.fragment() == Some("backups"))
    }))
}

fn exercise(app: &AppHandle, tmp: &tempfile::TempDir) -> wumode_core::Result<i32> {
    if std::env::args().any(|a| a == "--second") {
        return Ok(71);
    }
    if !until(|| READY.load(Ordering::Acquire)) {
        return Ok(72);
    }
    let Some(w) = app.get_webview_window("main") else {
        return Ok(73);
    };
    if std::env::args_os().skip(1).eq(["--patrol-smoke"]) {
        let d=app.state::<Arc<Desktop>>();
        if d.dir != tmp.path().join("state"){return Ok(164)}
        let roots=[tmp.path().join("first"),tmp.path().join("second")];
        for root in &roots {
            std::fs::create_dir(root)?;
            std::fs::write(root.join("example.txt"),"baseline")?;
        }
        let ids=wumode_core::saved::remember_all(&d.dir,&roots)?;
        use wumode_core::reports::plan::{self,Config,Rule};
        let cfg=Config{roots:ids.iter().map(|id|Rule{id:*id,threshold:1}).collect(),persistent:true,limit:20,delta:50,..Default::default()};
        plan::persist(&d.dir,Some(&cfg))?;
        {
            let mut j=d.job.lock().unwrap();
            j.patrol.config=plan::restore(&d.dir)?.ok_or("restore")?;
            j.sequence+=1;
        }
        for n in 1..=2{
            reports::tick(d.inner());
            if !until(||d.job.lock().unwrap().grant.is_none()) || history(&d.dir)?.len()!=n {return Ok(165+n as i32)}
        }
        reports::tick(d.inner());
        if d.job.lock().unwrap().grant.is_some() || history(&d.dir)?.len()!=2 {return Ok(168)}
        thread::sleep(Duration::from_secs(1));
        std::fs::File::create(roots[0].join("growth.bin"))?.set_len(1<<30)?;
        d.job.lock().unwrap().patrol.fixture(ids[0]);
        reports::tick(d.inner());
        if !until(||d.job.lock().unwrap().grant.is_none()) || history(&d.dir)?.len()!=3 {return Ok(169)}
        if !until(||{
            let _=w.eval(r#"if((!location.hash || location.hash==='#folders') && !document.querySelector('.patrol-panel') && document.querySelector('[data-folder-scope]')){document.querySelector('[data-folder-scope]').click();location.hash='folders'}else if(location.hash==='#folders' && document.querySelector('.patrol-growth') && document.querySelector('[role=switch][aria-checked=true]')){document.querySelector('.patrol-growth .actions button').click();location.hash='files'}else if(location.hash==='#files' && document.querySelector('.patrol-growth .file')?.textContent.includes('growth.bin')){document.querySelector('[role=switch][aria-checked=true]').click();location.hash='stop'}else if(location.hash==='#stop' && document.querySelector('[role=switch][aria-checked=false]'))location.hash='verified'"#);
            w.url().is_ok_and(|s|s.fragment()==Some("verified"))
        }){return Ok(170)}
        if plan::restore(&d.dir)?.is_some() || history(&d.dir)?.len()!=3{return Ok(171)}
        return Ok(0)
    }
    if std::env::args_os().skip(1).eq(["--backup-review-smoke"]) {
        return Ok(if backup_review_only(&w)? { 0 } else { 98 });
    }
    let reveal=std::env::args_os().skip(1).eq(["--space-reveal"]);
    if reveal || std::env::args_os().skip(1).eq(["--space-smoke"]) {
        let desktop=app.state::<Arc<Desktop>>();
        if !desktop.dir.starts_with(tmp.path()){return Ok(139)}
        // Pure configuration readback. Neither model is contacted.
        for (purpose,protocol) in [(model_settings::Use::Explain,"ollama"),(model_settings::Use::Default,"open_ai_compatible")] {
            let pref=serde_json::from_value(serde_json::json!({"protocol":protocol,"endpoint":"http://127.0.0.1:11434","model":protocol,"timeout_seconds":30,"credential":"anonymous"}))?;
            model_settings::update(&desktop.dir,purpose,0,Some(pref))?;
        }
        let root=tmp.path().join("space");
        std::fs::create_dir_all(root.join("B/sub"))?;
        std::fs::create_dir(root.join("A"))?;
        for (path,mib) in [("root.bin",10),("A/big.bin",60),("B/sub/mid.bin",30)]{
            std::fs::File::create(root.join(path))?.set_len(mib<<20)?;
        }
        for (path,data) in [("A/one.gguf","same"),("A/two.gguf","same"),("A/sub/one.gguf","diff")] {
            let file=root.join(path);
            std::fs::create_dir_all(file.parent().unwrap())?;
            std::fs::write(file,data)?;
        }
        let grant=Grant::local(&root,std::slice::from_ref(&desktop.dir),false)?.quick()?;
        scan(&desktop.dir,&worker_image()?,&grant,|_|{})?;
        desktop.job.lock().unwrap().sequence+=1;
        let script=r#"(()=>{
        const get=s=>document.querySelector(s),row=()=>get('.space [data-index]');
        if(!location.hash&&get('.measures')?.innerText.includes('60.0%')&&row()?.textContent.trim()==='A'){
          location.hash='enter';row().click()
        }else if(location.hash==='#enter'&&row()?.textContent.trim()==='big.bin'){
          location.hash='check';get('[data-check-files]').click()
        }else if(location.hash==='#check'&&get('[data-start-check]')&&get('select[aria-label="查重范围"]')?.value==='A'){
          location.hash='deny';get('[data-start-check]').click()
        }else if(location.hash==='#deny'&&get('.duplicates')?.textContent.includes('已取消')){
          location.hash='verify';get('[data-start-check]').click()
        }else if(location.hash==='#verify'&&document.querySelectorAll('.duplicates .member').length===2&&
          get('.duplicates .groups').innerText.includes('two.gguf')&&!get('.duplicates .groups').innerText.includes('sub')){
          location.hash='close';get('[aria-label="收起查重"]').click()
        }else if(location.hash==='#close'&&!get('[data-start-check]')){
          location.hash='selected';row().click()
        }else if(location.hash==='#selected'&&get('dialog[open] [data-locate]')&&
          get('dialog[open] select[aria-label="分析模型"]')?.options.length===2&&!get('[data-duplicates]')){
          location.hash='detail';get('dialog[open] header button').click()
        }else if(location.hash==='#detail'&&!get('dialog[open]')){
          location.hash='up';get('[data-up]').click()
        }else if(location.hash==='#up'&&row()?.textContent.trim()==='A'&&document.activeElement===row()){
          location.hash='returned'
        }
        })()"#;
        if !until(||{
            let _=w.eval(script);
            // Only answer this synthetic window's owned duplicate-check prompt.
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let url=w.url().ok();
            let phase=url.as_ref().and_then(|u|u.fragment());
            if matches!(phase, Some("deny"|"verify")) && let Ok(owner)=w.hwnd() {
                unsafe {
                    let dialog=GetLastActivePopup(owner.0);
                    let mut title=[0u16;64];
                    let n=GetWindowTextW(dialog,title.as_mut_ptr(),64);
                    if n>0 && GetWindow(dialog,GW_OWNER)==owner.0
                        && String::from_utf16_lossy(&title[..n as usize])=="确认本次内容查重" {
                        let answer=if phase==Some("deny"){IDNO}else{IDYES};
                        PostMessageW(dialog,WM_COMMAND,answer as usize,0);
                    }
                }
            }
            phase==Some("returned")
        }){return Ok(151)}
        // Preserve the regular scan location-stamp regression after quick inventory.
        let grant=Grant::local(&root,std::slice::from_ref(&desktop.dir),false)?;
        let run=scan(&desktop.dir,&worker_image()?,&grant,|_|{})?;
        let item=wumode_core::map_file(&desktop.dir,run.id,r"A\big.bin")?;
        let expected=std::fs::canonicalize(root.join("A/big.bin"))?;
        grant.locate(&desktop.dir,run.id,item.entry,|path|{
            assert_eq!(path,expected);
            if reveal { vault::reveal(path)?; }
            Ok(())
        })?;
        if reveal { thread::sleep(Duration::from_secs(60)); }
        std::fs::rename(root.join("A/big.bin"),root.join("moved"))?;
        if grant.locate(&desktop.dir,run.id,item.entry,|_|Ok(())).is_ok(){return Ok(152)}
        std::fs::File::create(root.join("A/big.bin"))?.set_len(60<<20)?;
        if grant.locate(&desktop.dir,run.id,item.entry,|_|Ok(())).is_ok(){return Ok(153)}
        return Ok(0)
    }
    if std::env::args_os().skip(1).eq(["--codex-settings-smoke"]) {
        // Exercise real IPC against disposable preferences. No model invocation.
        let desktop = app.state::<Arc<Desktop>>();
        if !desktop.dir.starts_with(tmp.path()) {
            return Ok(139);
        }
        let script = r#"(()=>{
        const find=s=>document.querySelector(s);
        if (!find('.wu-settings'))return find('[data-access]')?.click();
        const ai=find('.wu-tabs button:nth-child(2)');
        if(ai?.getAttribute('aria-pressed')==='false')return ai.click();
        const box=find('input[aria-label="将本机 Codex 设为默认 AI"]');
        if(!box||box.disabled&&!box.checked)return;
        if(!box.checked&&!location.hash){location.hash='saving';box.click();return}
        if(box.checked&&find('.wu-lead h2')?.textContent.includes('Codex')){
            if(location.hash==='#saving'){
                location.hash='reload';
                find('.wu-tabs button:first-child').click();
            }else if(location.hash==='#reload'){
                location.hash='saved';
            }
        }
        })()"#;
        if !until(|| {
            let _ = w.eval(script);
            w.url().is_ok_and(|url| url.fragment() == Some("saved"))
        }) {
            return Ok(140);
        }
        return Ok(0);
    }
    if std::env::args_os().skip(1).eq(["--settings-smoke"]) {
        // Only interact with the disposable WebView; never save or connect.
        for (selector, marker) in [
            ("[data-access]", "settings-open"),
            (
                ".wu-settings .wu-tabs button:nth-child(4)",
                "settings-advanced",
            ),
            (
                ".wu-settings .settings-tabs button:nth-child(2)",
                "settings-ai",
            ),
            (".wu-settings [data-model-settings]", "settings-model"),
            ("dialog[open] [data-purpose]", "settings-purpose"),
            ("dialog[open] header button", "model-close"),
            (".wu-settings [aria-label=关闭设置]", "settings-close"),
            ("[data-tasks]", "settings-tasks"),
        ] {
            let script = format!(
                r#"(() => {{
                    const node = document.querySelector('{selector}');
                    if (node && node.getClientRects().length && location.hash !== '#{marker}') {{
                        node.click();
                        location.hash = '{marker}';
                    }}
                }})()"#
            );
            if !until(|| {
                let _ = w.eval(&script);
                w.url().is_ok_and(|url| url.fragment() == Some(marker))
            }) {
                eprintln!("settings smoke failed at {marker}");
                return Ok(138);
            }
        }
        return Ok(0);
    }
    let state = app.state::<Arc<Desktop>>();
    if std::env::args_os().skip(1).eq(["--desktop-batch"]) {
        // Read-only exercise. Never click dispatch, approval or handoff.
        w.eval("document.querySelector('[data-tasks]')?.click()")?;
        if !until(|| {
            let _=w.eval("var checkButton=document.querySelector('.queue article button'); if(checkButton && checkButton.textContent.trim()==='核对依赖'){checkButton.click();location.hash='checking-batch'}");
            w.url()
                .is_ok_and(|s| s.fragment() == Some("checking-batch"))
        }) {
            return Ok(103);
        }
        let script = if wumode_core::names::env_var("WUMODE_TEST_WINDOW", "WITCHUP_TEST_WINDOW").as_deref() == Ok("stale") {
            "if(document.querySelector('.queue article')?.textContent.includes('无法确认依赖') && document.querySelector('[data-batch-start]')?.disabled)location.hash='batch-result'"
        } else {
            "if(document.querySelector('.queue article')?.textContent.includes('依赖已核对') && document.querySelector('[data-batch-start]')?.disabled===false)location.hash='batch-result'"
        };
        return Ok(
            if until(|| {
                let _ = w.eval(script);
                w.url().is_ok_and(|s| s.fragment() == Some("batch-result"))
            }) {
                0
            } else {
                104
            },
        );
    }
    if std::env::args_os().any(|a| a == "--restore-test") {
        let saved =
            wumode_core::tools::proposal::latest(&state.dir, None)?.ok_or("missing answer")?;
        if saved.pending
            || !saved.answer.contains("Orchid")
            || !saved.answer.contains("Cedar")
            || !saved.answer.contains('\n')
        {
            return Ok(91);
        }
        w.eval("document.querySelector('[data-tasks]')?.click()")?;
        if !until(|| {
            let _=w.eval("var btn=document.querySelector('[data-open-answer]'); if(btn){btn.click();location.hash='selected-task'}");
            w.url().is_ok_and(|s| s.fragment() == Some("selected-task"))
        }) {
            return Ok(93);
        }
        return Ok(
            if until(|| {
                let _=w.eval("var elSaved = document.querySelector('[data-restored]'); if(elSaved?.textContent.includes('Orchid') && elSaved.textContent.includes('Cedar')) location.hash='verified-local-answer'");
                w.url()
                    .is_ok_and(|s| s.fragment() == Some("verified-local-answer"))
            }) {
                0
            } else {
                92
            },
        );
    }
    if std::env::args_os().any(|a| a == "--desktop-schedule") {
        if wumode_core::names::env_var("WUMODE_TEST_WINDOW", "WITCHUP_TEST_WINDOW").as_deref() != Ok("decline") {
            return Ok(96);
        }
        w.eval("document.querySelector('[data-tasks]')?.click()")?;
        if !until(|| {
            let _ = w.eval("document.querySelector('[data-dispatch]')?.click()");
            state.job.lock().unwrap().card.is_some()
        }) {
            return Ok(97);
        }
        return proposal_test(&w, &state);
    }
    if std::env::args_os().any(|a| a == "--desktop-proposal") {
        return proposal_test(&w, &state);
    }
    let expected = if std::env::args_os().any(|a| a == "--expect-mismatch") {
        Some(Observation::Mismatch)
    } else if std::env::args_os().any(|a| a == "--expect-unavailable") {
        Some(Observation::Unavailable)
    } else if std::env::args_os().any(|a| a == "--check-active") {
        Some(Observation::Matched)
    } else {
        None
    };
    if state.job.lock().unwrap().startup_check != expected {
        return Ok(82);
    }
    if app.tray_by_id("wumode").is_none() {
        return Ok(74);
    }
    let generation = state.monitor.lock().unwrap().start();
    if state.monitor.lock().unwrap().read(generation).is_none() {
        return Ok(80);
    }
    w.close()?;
    if !until(|| matches!(w.is_visible(), Ok(false))) {
        return Ok(75);
    }
    // Hiding keeps the opted-in, reduced-rate sampler alive until tray revocation.
    if !until(|| state.background.lock().unwrap().is_some()) {
        return Ok(93);
    }
    tray_action(app, "stop_monitor");
    if state.monitor.lock().unwrap().read(generation).is_some() {
        return Ok(81);
    }
    tray_action(app, "open");
    if !until(|| matches!(w.is_visible(), Ok(true))) {
        return Ok(126);
    }
    w.minimize()?;
    if !until(|| matches!(w.is_minimized(), Ok(true))) {
        return Ok(127);
    }
    tray_action(app, "open");
    if !until(|| matches!(w.is_minimized(), Ok(false)) && matches!(w.is_visible(), Ok(true))) {
        return Ok(128);
    }
    let root = tmp.path().join("sample");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("visible"), b"fixture")?;
    std::fs::create_dir_all(root.join("parent/child"))?;
    std::fs::write(root.join("parent/child/file with spaces"), b"fixture")?;
    let image = worker_image()?;
    for kind in [
        wumode_core::cache::Kind::Npm,
        wumode_core::cache::Kind::Pip,
        wumode_core::cache::Kind::Uv,
    ] {
        let dir = tmp.path().join("cache-sample").join(kind.location());
        std::fs::create_dir_all(dir.join("nested"))?;
        std::fs::write(dir.join("nested/sample"), b"fixture")?;
        std::fs::write(dir.join(".env"), b"private")?;
        std::fs::hard_link(dir.join(".env"), dir.join("alias"))?;
        let grant = Grant::local(&dir, &[], false)?;
        let result = wumode_core::cache::measure(&grant, &image, &|| true)?;
        if result.files != 1
            || result.bytes != 7
            || result.skipped != 2
            || result.truncated
            || wumode_core::cache::measure(&grant, &image, &|| false).is_ok()
            || std::fs::read(dir.join("nested/sample"))? != b"fixture"
        {
            return Ok(107);
        }
    }
    let saved = wumode_core::saved::remember(&state.dir, &root)?;
    let g = wumode_core::saved::authorize(&state.dir, saved, true, |_| true)?;
    let first = scan(&state.dir, &image, &g, |_| {})?;
    if first.files != 2 || first.bytes != 14 {
        return Ok(76);
    }
    state.job.lock().unwrap().sequence += 1;
    w.close()?;
    if !until(|| matches!(w.is_visible(), Ok(false))) {
        return Ok(129);
    }
    let mut second = Command::new(std::env::current_exe()?)
        .arg("--second")
        .spawn()?;
    if !until(|| matches!(w.is_visible(), Ok(true))) || !second.wait()?.success() {
        return Ok(77);
    }
    if app.tray_by_id("wumode").is_none()
        || wumode_core::page(&state.dir, first.id, "", 0)?.len() != 2
    {
        return Ok(78);
    }
    if !until(|| {
        let _=w.eval(r#"if(!location.hash && document.querySelectorAll('.space-files tbody tr').length===2){
        document.querySelector('[data-duplicates]')?.click();location.hash='filter'
        }else if(location.hash==='#filter'){
        const groups=Array.from(document.querySelectorAll('.space-files tbody tr td:nth-child(2)'),cell=>cell.textContent.trim());
        if(groups.length===2 && /^重复组 [1-9]\d*$/.test(groups[0]) && groups[0]===groups[1]){
        document.querySelector('[data-folders]')?.click();location.hash='root'}
        }else if(location.hash==='#root' && document.querySelector('[data-child]')?.textContent.includes('parent')){
        document.querySelector('[data-child]').click();location.hash='parent'
        }else if(location.hash==='#parent' && document.querySelector('[data-child]')?.textContent.includes('child')){
        document.querySelector('[data-child]').click();location.hash='child'
        }else if(location.hash==='#child' && !document.querySelector('[data-child]') && document.querySelector('.space tbody')?.innerText.includes('100.0%')){
        location.hash='drilled'
        }"#);
        w.url().is_ok_and(|s| s.fragment() == Some("drilled"))
    }) {
        return Ok(94);
    }
    w.eval("document.querySelector('[data-environment]')?.click()")?;
    if !until(|| {
        let _=w.eval("if(document.querySelector('[data-env-review]')&&document.querySelector('[data-sync-skill]')&&document.querySelectorAll('main nav button').length===8)location.hash='environment-idle'");
        w.url()
            .is_ok_and(|s| s.fragment() == Some("environment-idle"))
    }) {
        return Ok(114);
    }
    if !backup_review_only(&w)? {
        return Ok(98);
    }
    let rows = wumode_core::page(&state.dir, first.id, "file with spaces", 0)?;
    let entry = rows.first().ok_or("missing fixture")?.entry;
    let mismatched = Grant::local(&root, &[], false)?;
    if mismatched
        .locate(&state.dir, first.id, entry, |_| panic!("scope mismatch"))
        .is_ok()
    {
        return Ok(110);
    }
    let renewed = Grant::local(&root, std::slice::from_ref(&state.dir), false)?;
    let name = root.join("parent/child/file with spaces");
    let expected = std::fs::canonicalize(&name)?;
    renewed.locate(&state.dir, first.id, entry, |path| {
        assert_eq!(path, expected);
        Ok(())
    })?;
    std::fs::rename(&name, name.with_extension("old"))?;
    if renewed
        .locate(&state.dir, first.id, entry, |_| panic!("missing file"))
        .is_ok()
    {
        return Ok(123);
    }
    std::fs::write(&name, b"fixture")?;
    if renewed
        .locate(&state.dir, first.id, entry, |_| Ok(()))
        .is_ok()
    {
        return Ok(95);
    }
    use wumode_core::cleanup as holds;
    let folder = tmp.path().join("retention");
    std::fs::create_dir(&folder)?;
    let path = folder.join("example.tmp");
    std::fs::write(&path, b"fixture")?;
    std::fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(31 * 86400))?;
    holds::add(&state.dir, &folder, "allow")?;
    let grant = Grant::local(&folder, std::slice::from_ref(&state.dir), true)?;
    let run = scan(&state.dir, &image, &grant, |_| {})?;
    state.job.lock().unwrap().sequence += 1;
    let p = holds::Preview::inspect(&state.dir, &folder, run.id)?;
    if std::fs::read(&path)? != b"fixture" || !holds::records(&state.dir)?.holds.is_empty() {
        return Ok(119);
    }
    if tauri::async_runtime::block_on(cleanup::cleanup_hold(
        app.state(),
        w.clone(),
        u64::MAX,
        vec![p.rows[0].entry],
        Some(true),
        None,
    ))
    .is_ok()
    {
        return Ok(121);
    }
    let id = p.apply(&state.dir, &image, p.rows.first().ok_or("missing preview")?)?;
    w.eval("document.querySelector('[data-cleanup]')?.click()")?;
    if !until(|| {
        let _=w.eval("if(document.querySelector('main')?.textContent.includes('example.tmp') && document.querySelector('main').textContent.includes('已核验') && document.querySelector('main').textContent.includes('自动清除已关闭'))location.hash='held'");
        w.url().is_ok_and(|s| s.fragment() == Some("held"))
    }) {
        return Ok(101);
    }
    holds::restore(&state.dir, &folder, id, &image)?;
    w.eval("document.querySelector('[data-refresh-holds]')?.click()")?;
    if std::fs::read(path)? != b"fixture"
        || !until(|| {
            let _=w.eval("if(document.querySelector('main')?.textContent.includes('暂无隔离文件') && document.querySelector('main').textContent.split('已核验').length>=3)location.hash='restored'");
            w.url().is_ok_and(|s| s.fragment() == Some("restored"))
        })
    {
        return Ok(102);
    }
    w.eval("document.querySelectorAll('[data-operation]')[1]?.click()")?;
    if !until(|| {
        let _=w.eval("if(document.querySelector('[data-operation-result]')?.innerText.includes('已恢复'))location.hash='linked-operation'");
        w.url()
            .is_ok_and(|s| s.fragment() == Some("linked-operation"))
    }) {
        return Ok(120);
    }
    w.eval("document.querySelector('[data-monitor]')?.click()")?;
    if !until(|| {
        let _=w.eval(r#"(() => {
            const get = selector => document.querySelector(selector);
            const start = get('[data-monitor-start]');
            const limit = get('[data-sample-limit]');
            if(location.hash==='#linked-operation' && start){
                start.click();location.hash='sampling';
            }else if(location.hash==='#sampling' && limit && document.querySelectorAll('main tbody tr').length>=2){
                const metric=get('select[aria-label="监控指标"]');
                metric.value='memory';metric.dispatchEvent(new Event('change'));
                limit.value='10';limit.dispatchEvent(new Event('change'));
                location.hash='memory';
            }else if(location.hash==='#memory' && get('.trend svg')?.getBoundingClientRect().height>70 && get('.trend svg circle')){
                get('[data-monitor-vault]').click();location.hash='vault';
            }else if(location.hash==='#vault' && get('[data-folders]')?.getAttribute('aria-pressed')==='true'){
                get('[data-folders]').previousElementSibling.click();
            }else if(location.hash==='#vault' && get('[data-duplicates]')?.checked){
                get('[data-monitor]').click();location.hash='again';
            }else if(location.hash==='#again' && start && !limit){
                start.click();location.hash='opted';
            }else if(location.hash==='#opted' && limit?.value==='10' && get('select[aria-label="监控指标"]')?.value==='memory'  && !get('[data-active-requests]')?.checked){
                get('main header button').click();location.hash='stopping';
            }else if(location.hash==='#stopping' && start && !limit){
                location.hash='clean-monitor';
            }
        })()"#);
        w.url().is_ok_and(|s| s.fragment() == Some("clean-monitor"))
    }) {
        return Ok(103);
    }
    w.eval("document.querySelector('[data-tasks]')?.click()")?;
    if !until(|| {
        let _ = w.eval(
            r#"(() => {
            const panel=document.querySelector('details.install');
            if(!panel)return;
            const tools=panel.closest('details.wu-sheet');
            if(tools&&!tools.open){tools.querySelector('summary').click();return;}
            const choice=panel.querySelector('select');
            const buttons=panel.querySelectorAll('button');
            if(!panel.open){
                panel.open=true;
                choice.value='gemini';
                choice.dispatchEvent(new Event('change'));
                buttons[0].click();
            }else if(panel.innerText.includes('安装状态未知')){
                buttons[2].click();
            }else if(panel.innerText.includes('尚未选择候选文件')){
                document.querySelector('aside button').click();
                location.hash='tool-check';
            }
        })()"#,
        );
        w.url().is_ok_and(|s| s.fragment() == Some("tool-check"))
    }) {
        return Ok(104);
    }
    if !until(|| {
        let _ = w.eval(r#"(() => {
            const field=document.querySelector('[data-filter]');
            const dialog=document.querySelector('main[aria-labelledby=access-title],dialog[aria-labelledby=desk-title]');
            const key=(key,mods={})=>window.dispatchEvent(new KeyboardEvent('keydown',{key,cancelable:true,...mods}));
            if(!field||!dialog)return;
            if(location.hash==='#tool-check'){
                key('f',{ctrlKey:true});
                if(document.activeElement!==field)return;
                field.value='fixture';field.dispatchEvent(new Event('input',{bubbles:true}));
                key('F1');location.hash='help';
            }else if(dialog.open||dialog.matches('main')){
                const title=dialog.querySelector('h1,h2').textContent;
                const expected={'#help':'键盘快捷键','#inbox':'需处理','#permissions':'设置'};
                if(expected[location.hash]===title&&field.value==='fixture')
                    dialog.querySelector(dialog.matches('main')?'[aria-label=关闭设置]':'button').click();
            }else if(document.activeElement===field){
                if(location.hash==='#help'){
                    key('Home',{altKey:true});location.hash='inbox';
                }else if(location.hash==='#inbox'){
                    key('E',{ctrlKey:true,shiftKey:true});location.hash='permissions';
                }else if(location.hash==='#permissions'){
                    key('Escape');if(!field.value)location.hash='keys';
                }
            }
        })()"#);
        w.url().is_ok_and(|s| s.fragment() == Some("keys"))
    }) {
        return Ok(105);
    }
    w.eval("document.querySelector('[data-apps]')?.click()")?;
    if !until(|| {
        let _=w.eval("if(document.querySelector('main h1')?.innerText==='安装清单' && document.querySelector('main')?.innerText.includes('读取清单') && !document.querySelector('main table'))location.hash='apps-idle'");
        w.url().is_ok_and(|s| s.fragment() == Some("apps-idle"))
    }) {
        return Ok(106);
    }
    w.eval("document.querySelector('aside button')?.click()")?;
    if !until(|| {
        let _=w.eval("var panelChoice=document.querySelector('[data-scan-choices]');if(panelChoice){panelChoice.open=true;if(panelChoice.querySelector('.choice')?.innerText.includes('sample'))location.hash='saved-root'}");
        w.url().is_ok_and(|s| s.fragment() == Some("saved-root"))
    }) {
        return Ok(108);
    }
    wumode_core::saved::forget(&state.dir, saved)?;
    if wumode_core::saved::authorize(&state.dir, saved, false, |_| true).is_ok() {
        return Ok(109);
    }
    if !until(|| {
        let _=w.eval("var explain=document.querySelector('[data-explain]');if(explain){explain.open=true;if(explain.querySelector('[data-models]')&&!explain.querySelector('[data-ask]')&&!explain.querySelector('[data-select-facts]'))location.hash='empty-provider'}");
        w.url()
            .is_ok_and(|s| s.fragment() == Some("empty-provider"))
    }) {
        return Ok(113);
    }
    w.eval("document.querySelector('[data-explain]').open=false;document.querySelector('[data-model-filter]')?.click()")?;
    if !until(|| {
        let _=w.eval(r#"(() => {
            const field=document.querySelector('textarea[aria-label="粘贴 JSON"]');
            if(!field)return;
            const panel=field.closest('details');
            panel.open=true;
            if(panel.innerText.includes('缺少模型')){location.hash='missing-model';return}
            if(panel.querySelector('[role=status]')?.innerText.includes('未能确认'))location.hash='review-rejected';
            if(panel.dataset.reviewed)return;
            field.value=JSON.stringify({"1":{class_type:"Loader",inputs:{model:"missing.pt"}}});
            field.dispatchEvent(new Event('input',{bubbles:true}));
            queueMicrotask(()=>{panel.dataset.reviewed='yes';panel.querySelector('[data-analyze]').click()});
        })()"#);
        w.url().is_ok_and(|s| s.fragment() == Some("missing-model"))
    }) {
        if w.url()
            .is_ok_and(|s| s.fragment() == Some("review-rejected"))
        {
            return Ok(112);
        }
        return Ok(111);
    }
    w.eval("document.querySelector('[data-processes]')?.click()")?;
    if !until(|| {
        let _=w.eval("if(document.querySelector('[data-read-processes]') && document.querySelector('[data-resident]') && document.querySelector('[data-docker]') && !document.querySelector('main table'))location.hash='process-idle'");
        w.url().is_ok_and(|s| s.fragment() == Some("process-idle"))
    }) {
        return Ok(110);
    }
    let trial = wumode_core::saved::remember(&state.dir, &root)?;
    let count = history(&state.dir)?.len();
    state.job.lock().unwrap().patrol.fixture(trial);
    reports::tick(state.inner());
    if !until(|| state.job.lock().unwrap().grant.is_none())
        || history(&state.dir)?.len() != count + 1
    {
        return Ok(115);
    }
    reports::tick(state.inner());
    if state.job.lock().unwrap().grant.is_some() || history(&state.dir)?.len() != count + 1 {
        return Ok(116);
    }
    state.job.lock().unwrap().patrol = Default::default();
    wumode_core::saved::forget(&state.dir, trial)?;
    w.eval("document.querySelector('[data-report]')?.click()")?;
    if !until(|| {
        let _=w.eval("if(document.querySelector('[data-patrol-title]')&&!document.querySelector('[data-arm]')&&document.querySelector('main meter'))location.hash='patrol-ready'");
        w.url().is_ok_and(|s| s.fragment() == Some("patrol-ready"))
    }) {
        return Ok(117);
    }
    w.eval("document.querySelector('[data-observe]')?.click()")?;
    if !until(|| {
        let _=w.eval(r#"(() => {
            const main=document.querySelector('main');
            if(!main||main.querySelector('article'))return;
            if(main.querySelector('[data-list]'))main.querySelector('button').click();
            else if(main.querySelector('[data-open]')?.disabled&&main.querySelector('input')?.checked===false)location.hash='home-disabled';
        })()"#);
        w.url().is_ok_and(|s| s.fragment() == Some("home-disabled"))
    }) {
        return Ok(125);
    }
    w.eval("document.querySelector('[data-editor]')?.click()")?;
    if !until(|| {
        let _=w.eval("if(document.querySelector('[data-inspect]')&&document.querySelector('[data-journals]')&&!document.querySelector('[data-apply]')&&!document.querySelector('main textarea'))location.hash='editor-empty'");
        w.url().is_ok_and(|s| s.fragment() == Some("editor-empty"))
    }) {
        return Ok(122);
    }
    let long = tmp.path().join("long-job");
    std::fs::create_dir(&long)?;
    for i in 0..256 {
        std::fs::write(long.join(format!("part-{i}.bin")), [1; 4096])?;
    }
    if !service::exercise(state.inner(), &long)? {
        return Ok(118);
    }
    let ids = [
        wumode_core::saved::remember(&state.dir, &root)?,
        wumode_core::saved::remember(&state.dir, &long)?,
    ];
    let mut grants = wumode_core::saved::batch(&state.dir, &ids, false, |_| true)?;
    let total = history(&state.dir)?.len();
    begin_selected(
        state.inner().clone(),
        worker_image()?,
        grants.remove(0),
        false,
        Some(ids[0]),
        vec![(ids[1], grants.remove(0))],
    )?;
    if !until(|| state.job.lock().unwrap().grant.is_none())
        || history(&state.dir)?.len() != total + 2
        || history(&state.dir)?[0].files != 256
    {
        return Ok(127);
    }
    if state.job.lock().unwrap().model_lists.len() != 2 {
        return Ok(130);
    }
    let mut reversed = wumode_core::saved::batch(&state.dir, &[ids[1], ids[0]], true, |_| true)?;
    let prior = history(&state.dir)?[0].id;
    begin_selected(
        state.inner().clone(),
        worker_image()?,
        reversed.remove(0),
        false,
        Some(ids[1]),
        vec![(ids[0], reversed.remove(0))],
    )?;
    stop(state.inner());
    if !until(|| state.job.lock().unwrap().grant.is_none())
        || !state.job.lock().unwrap().pending_roots.is_empty()
        || !state.job.lock().unwrap().model_lists.is_empty()
        || history(&state.dir)?
            .iter()
            .any(|row| row.id > prior && (row.status == "complete" || row.status == "partial"))
    {
        return Ok(129);
    }
    wumode_core::saved::forget(&state.dir, ids[0])?;
    if wumode_core::saved::batch(&state.dir, &ids, false, |_| true).is_ok() {
        return Ok(128);
    }
    Ok(0)
}

// Only the explicitly selected disposable smoke build drives the real buttons.
fn proposal_test(w: &tauri::WebviewWindow, d: &Desktop) -> wumode_core::Result<i32> {
    use wumode_core::tools::proposal::Phase;
    let mode = wumode_core::names::env_var("WUMODE_TEST_WINDOW", "WITCHUP_TEST_WINDOW")?;
    let expected = match mode.as_str() {
        "success" if wumode_core::names::env_var_os("WUMODE_TEST_CODEX_BASELINE", "WITCHUP_TEST_CODEX_BASELINE").is_some() => Phase::Applied,
        "unconfirmed" if wumode_core::names::env_var("WUMODE_TEST_NATIVE_CHECK", "WITCHUP_TEST_NATIVE_CHECK").as_deref() == Ok("dsh") => {
            Phase::Unknown
        }
        "success" => Phase::Proposed,
        "decline" => Phase::Declined,
        "local" | "remote" | "offline" => Phase::Stopped,
        _ => return Ok(83),
    };
    let start = Instant::now();
    let mut running = false;
    let mut pending = false;
    while start.elapsed() < Duration::from_secs(60) {
        let Some(phase) = d.job.lock().unwrap().card.as_ref().map(|c| c.phase) else {
            return Ok(84);
        };
        let native = d
            .job
            .lock()
            .unwrap()
            .card
            .as_ref()
            .and_then(|c| c.native_fixture());
        if phase == Phase::Review
            && native.map(|(t, _)| t) != wumode_core::names::env_var("WUMODE_TEST_NATIVE_CHECK", "WITCHUP_TEST_NATIVE_CHECK").ok().as_deref()
        {
            return Ok(87);
        }
        if phase == Phase::Proposed && native.is_some_and(|(_, verified)| !verified) {
            return Ok(88);
        }
        match phase {
            Phase::Review if mode == "decline" => {
                w.eval("document.querySelector('[data-phase=review] [data-stop]')?.click()")?
            }
            Phase::Review => {
                w.eval("document.querySelector('[data-phase=review] [data-approve]')?.click()")?
            }
            Phase::ChangeReview if expected == Phase::Applied => {
                w.eval(
                    "document.querySelector('[data-phase=change_review] [data-apply]')?.click()",
                )?;
            }
            Phase::Running => {
                running = true;
                if mode == "local" {
                    w.eval("document.querySelector('[data-phase=running] [data-stop]')?.click()")?;
                }
            }
            Phase::StoppedPending if mode == "offline" => {
                pending = true;
                w.eval(
                    "document.querySelector('[data-phase=stopped_pending] [data-sync]')?.click()",
                )?;
            }
            p if p.finished() => {
                return Ok(
                    if p == expected
                        && (mode != "unconfirmed" || (running && native == Some(("dsh", false))))
                        && (mode != "local" || running)
                        && (mode != "offline" || pending)
                    {
                        0
                    } else {
                        85
                    },
                );
            }
            _ => (),
        }
        thread::sleep(Duration::from_millis(45));
    }
    Ok(86)
}
