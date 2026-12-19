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
pub fn directory(tmp: &tempfile::TempDir) -> witchup_core::Result<std::path::PathBuf> {
    let Ok(id) = std::env::var("WITCHUP_TEST_REOPEN") else {
        return Ok(tmp.path().join("state"));
    };
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid smoke scope".into());
    }
    let dir = std::env::temp_dir().join(format!("witchup-smoke-{id}"));
    if std::env::args_os().any(|a| a == "--desktop-proposal") {
        std::fs::create_dir(&dir)?;
    } else if !std::env::args_os().any(|a| a == "--restore-test")
        || !dir.join("witchup.db").is_file()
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
        let code = exercise(&app, &tmp).unwrap_or(79);
        drop(tmp);
        if code == 0 && TRAY_TEST.load(Ordering::Acquire) {
            tray_action(&app, "exit");
            return;
        }
        app.exit(code);
    });
}
fn exercise(app: &AppHandle, tmp: &tempfile::TempDir) -> witchup_core::Result<i32> {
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
        let script = if std::env::var("WITCHUP_TEST_WINDOW").as_deref() == Ok("stale") {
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
            witchup_core::tools::proposal::latest(&state.dir, None)?.ok_or("missing answer")?;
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
        if std::env::var("WITCHUP_TEST_WINDOW").as_deref() != Ok("decline") {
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
            if (!document.querySelector('dialog[aria-labelledby=access-title]')) document.querySelector('[data-access]')?.click();
            else if (!document.body.dataset.rechecked && document.querySelector('[data-recheck]') &&
                     ((document.querySelectorAll('dialog[aria-labelledby=access-title] code').length === 3 &&
                       document.querySelector('dialog[aria-labelledby=access-title] code')?.textContent.startsWith('https://')) ||
                      document.querySelector('dialog[aria-labelledby=access-title]').textContent.includes('绑定冲突'))) {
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
                    document.querySelector('dialog[aria-labelledby=access-title]')?.textContent.includes('当前离线') &&
                    !document.querySelector('dialog[aria-labelledby=access-title] code')) {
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
            "document.querySelector('dialog[aria-labelledby=access-title] header button')?.click()",
        )?;
    }
    if app.tray_by_id("witchup").is_none() {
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
        path: std::env::current_exe()?.with_file_name("witchup-file-worker.exe"),
        digest: PIN.ok_or("no worker")?,
    };
    let g = Grant::inventory(&root, &state.dir, &[private], true)?;
    if std::env::args_os().any(|arg| arg == "--tray-lifetime") {
        tray_action(app, "pause");
        if begin_scan(state.inner().clone(), image, g, false, |_| {}).is_ok()
            || !history(&state.dir)?.is_empty()
            || state.monitor.lock().unwrap().active() != Some(generation)
        {
            return Ok(116);
        }
        tray_action(app, "pause");
        if state.job.lock().unwrap().paused || state.background.lock().unwrap().is_none() {
            return Ok(117);
        }
        TRAY_TEST.store(true, Ordering::Release);
        return Ok(0);
    }
    let first = scan(&state.dir, &image, &g, |_| {})?;
    if first.files != (if vault_mode { 2 } else { 1 })
        || first.bytes != (if vault_mode { 14 } else { 7 })
        || first.excluded != 3
        || !witchup_core::page(&state.dir, first.id, marker, 0)?.is_empty()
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
    if app.tray_by_id("witchup").is_none()
        || witchup_core::page(&state.dir, first.id, "", 0)?.len()
            != (if vault_mode { 2 } else { 1 })
    {
        return Ok(78);
    }
    if vault_mode {
        if !until(|| {
            let _=w.eval(r#"if(!location.hash && document.querySelectorAll('tbody tr').length===2){
        document.querySelector('[data-duplicates]')?.click();location.hash='filter'
        }else if(location.hash==='#filter' && document.querySelectorAll('tbody tr').length===2 && document.querySelector('tbody')?.innerText.includes('内容重复')){
        document.querySelector('[data-folders]')?.click();location.hash='root'
        }else if(location.hash==='#root' && document.querySelector('[data-child]')?.textContent.includes('parent')){
        document.querySelector('[data-child]').click();location.hash='parent'
        }else if(location.hash==='#parent' && document.querySelector('[data-child]')?.textContent.includes('child')){
        document.querySelector('[data-child]').click();location.hash='child'
        }else if(location.hash==='#child' && !document.querySelector('[data-child]') && document.querySelector('tbody')?.innerText.includes('100.0%')){
        location.hash='drilled'
        }"#);
            w.url().is_ok_and(|s| s.fragment() == Some("drilled"))
        }) {
            return Ok(94);
        }
        w.eval("document.querySelector('[data-staging]')?.click()")?;
        if !until(|| {
            let _=w.eval("if(document.querySelector('main')?.textContent.includes('选择源和目标'))location.hash='staging'");
            w.url().is_ok_and(|s| s.fragment() == Some("staging"))
        }) {
            return Ok(98);
        }
        let rows = witchup_core::page(&state.dir, first.id, "file with spaces", 0)?;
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
        if std::env::var("WITCHUP_TEST_STAGE").as_deref() == Ok("1") {
            let source = tmp.path().join("cache");
            std::fs::create_dir(&source)?;
            std::fs::write(source.join("test.bin"), b"fixture")?;
            let target =
                tempfile::tempdir_in(std::env::current_exe()?.parent().ok_or("exe parent")?)?;
            if !vault::rehearsal(state.inner().clone(), &source, target.path())
                || std::fs::read(source.join("test.bin"))? != b"fixture"
                || std::fs::read(target.path().join("test.bin"))? != b"fixture"
            {
                return Ok(99);
            }
            if !until(|| {
                let _=w.eval("if(document.querySelector('main')?.textContent.includes('复核已有 1 个'))location.hash='rechecked'");
                w.url().is_ok_and(|s| s.fragment() == Some("rechecked"))
            }) {
                return Ok(100);
            }
        }
        use witchup_core::cleanup as holds;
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
        || app.tray_by_id("witchup").is_none()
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
            if (activity.open) document.querySelector('aside button:nth-of-type(2)')?.click();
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
          if (!document.querySelector('dialog[aria-labelledby=access-title][open]')) document.querySelector('[data-access]')?.click();
          else if (document.querySelector('dialog[aria-labelledby=access-title]')?.textContent.includes('服务和监听端口'))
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
          const d = document.querySelector('dialog[aria-labelledby=access-title]');
          if (!d) return;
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
            d.querySelector('header button')?.click();
          }
        })();
    "#.replace("TEST_PORT", &sink.local_addr()?.port().to_string());
    if !until(|| {
        let _ = restored.eval(&profile);
        let _ = restored.eval("if (!document.querySelector('dialog[aria-labelledby=access-title]')) document.querySelector('[data-monitor-start]')?.click();");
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
              document.querySelector('[data-space][aria-expanded=false]')?.click();
              const folder = document.querySelector('.space [data-index]');
              if (document.querySelector('.space .file')?.textContent.includes('fixture.gguf')
                  && document.querySelector('.space li')?.textContent.includes('100.0%')) {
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
) -> witchup_core::Result<i32> {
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
    begin_scan(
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
        || witchup_core::page(&state.dir, id, "", 0).is_ok()
        || witchup_core::page(&state.dir, baseline, "", 0)?.len() != 1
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
fn proposal_test(w: &tauri::WebviewWindow, d: &Desktop) -> witchup_core::Result<i32> {
    use witchup_core::tools::proposal::Phase;
    let mode = std::env::var("WITCHUP_TEST_WINDOW")?;
    let expected = match mode.as_str() {
        "success" if std::env::var_os("WITCHUP_TEST_CODEX_BASELINE").is_some() => Phase::Applied,
        "unconfirmed" if std::env::var("WITCHUP_TEST_NATIVE_CHECK").as_deref() == Ok("dsh") => {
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
            && native.map(|(t, _)| t) != std::env::var("WITCHUP_TEST_NATIVE_CHECK").ok().as_deref()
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
