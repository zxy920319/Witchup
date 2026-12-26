//! Windows supervisor for fixed, trusted adapters. No public raw invocation API.
use crate::Result;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        JobObjects::*, Pipes::PeekNamedPipe,
        SystemServices::PROCESS_MITIGATION_CHILD_PROCESS_POLICY, Threading::*,
        WindowsProgramming::PROCESS_CREATION_CHILD_PROCESS_RESTRICTED,
    },
};
use wumode_file_worker::Launch;
pub(super) mod channel;
pub(super) mod dsh_env;
#[cfg(test)]
mod lpac;

pub(super) fn stdin_limit(image: &Path, args: &[&str]) -> usize {
    if image.ends_with("codex.exe")
        && args.contains(&"exec")
        && ((args.contains(&"workspace-write") && !args.contains(&"--ephemeral"))
            || (args.contains(&"read-only") && args.contains(&"--ephemeral")))
    {
        65536
    } else if image.ends_with("DeepSeek Harness.exe") && args.contains(&"headless") {
        // Worktree turns use workspace-write. Ticket rubric uses the pinned
        // read-only analysis route, whose prompt already exceeds 2048 bytes.
        131072
    } else if image.ends_with("agy.exe")
        && args.contains(&"--input-format")
        && args.contains(&"stream-json")
    {
        131072
    } else if image.ends_with("node.exe")
        && args.first().is_some_and(|a| a.ends_with("codebuddy"))
        && args.contains(&"--print")
    {
        // Worktree turns and the ticket rubric pass the prompt on stdin.
        131072
    } else if image.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        n.eq_ignore_ascii_case("witchup.exe") || n.eq_ignore_ascii_case("wumode.exe")
    }) && args.last() == Some(&"complete")
    {
        65536
    } else {
        2048
    }
}
pub(super) fn environment(home: &Path) -> Result<BTreeMap<String, String>> {
    let mut env = BTreeMap::new();
    for k in ["SYSTEMROOT", "WINDIR", "TEMP", "TMP", "PROGRAMDATA"] {
        env.insert(k.into(), std::env::var(k)?);
    }
    env.insert("PATH".into(), format!(r"{}\System32", env["SYSTEMROOT"]));
    for (k, v) in [
        ("USERPROFILE", ""),
        ("LOCALAPPDATA", r"AppData\Local"),
        ("APPDATA", r"AppData\Roaming"),
    ] {
        env.insert(
            k.into(),
            home.join(v).to_str().ok_or("invalid profile")?.to_owned(),
        );
    }
    Ok(env)
}

fn ok(v: i32) -> io::Result<()> {
    if v == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
struct Attributes(Vec<usize>);
impl Attributes {
    fn new(count: u32) -> Result<Self> {
        let mut size = 0;
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size);
        }
        if size == 0 {
            return Err("attribute list".into());
        }
        let mut data = vec![0usize; size.div_ceil(size_of::<usize>())];
        unsafe {
            ok(InitializeProcThreadAttributeList(
                data.as_mut_ptr().cast(),
                count,
                0,
                &mut size,
            ))?
        }
        Ok(Self(data))
    }
    unsafe fn add<T>(&mut self, key: u32, value: &T) -> Result<()> {
        unsafe {
            ok(UpdateProcThreadAttribute(
                self.0.as_mut_ptr().cast(),
                0,
                key as usize,
                std::ptr::from_ref(value).cast(),
                size_of::<T>(),
                null_mut(),
                null(),
            ))?
        }
        Ok(())
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) }
    }
}
struct OwnedJob(OwnedHandle);
impl OwnedJob {
    fn new(single_process: bool) -> Result<Self> {
        unsafe {
            let h = CreateJobObjectW(null(), null());
            if h.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let job = Self(OwnedHandle::from_raw_handle(h));
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            limits.BasicLimitInformation.ActiveProcessLimit = if single_process { 1 } else { 16 };
            ok(SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size_of_val(&limits) as u32,
            ))?;
            Ok(job)
        }
    }
    fn active(&self) -> Result<u32> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        unsafe {
            ok(QueryInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                std::ptr::from_mut(&mut info).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            ))?
        }
        Ok(info.ActiveProcesses)
    }
    fn finish(&self) -> Result<()> {
        if self.active()? != 0 {
            unsafe { ok(TerminateJobObject(self.0.as_raw_handle(), 1))? }
            let start = Instant::now();
            while self.active()? != 0 {
                if start.elapsed() > Duration::from_secs(5) {
                    return Err("job exit unknown".into());
                }
                std::thread::sleep(Duration::from_millis(10))
            }
        }
        Ok(())
    }
}
fn identity(h: HANDLE, job: HANDLE, pid: u32, path: &Path) -> Result<Launch> {
    let mut image = vec![0u16; 32768];
    let mut size = image.len() as u32;
    let [mut created, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    let mut member = 0;
    unsafe {
        ok(QueryFullProcessImageNameW(
            h,
            0,
            image.as_mut_ptr(),
            &mut size,
        ))?;
        ok(IsProcessInJob(h, job, &mut member))?;
        ok(GetProcessTimes(
            h,
            &mut created,
            &mut exit,
            &mut kernel,
            &mut user,
        ))?;
        if member != 1
            || GetProcessId(h) != pid
            || !String::from_utf16(&image[..size as usize])?
                .eq_ignore_ascii_case(path.to_str().ok_or("invalid path")?)
        {
            return Err("unbound process".into());
        }
    }
    Ok(Launch {
        pid,
        created: (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
    })
}
pub(super) struct Run<'a> {
    pub single_process: bool,
    pub image: &'a Path,
    pub args: &'a [&'a str],
    pub cwd: &'a Path,
    pub env: BTreeMap<String, String>,
    pub input: &'a [u8],
    pub timeout: Duration,
}
pub(super) struct Output {
    pub agy_flags: bool,
    pub grok_flags: bool,
    pub codebuddy_flags: bool,
    pub code: u32,
    pub stdout: Vec<u8>,
    pub diagnostics: usize,
    pub diagnostic: Diagnostic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diagnostic {
    None,
    SkillConflict,
    PackageIdentity,
    Authentication,
    Permissions,
    Sandbox,
    Arguments,
    CatalogLoaded,
    RuntimeWarning,
    ProviderWarning,
    StorageWarning,
    Offline,
    Timeout,
    Other,
}
// From createModelListingCache in the pinned Headless build. This is
// informational only for the two pinned DeepSeek adapters and the official
// origin. No other line, missing LF, error, alternate endpoint or skipped row.
fn catalog_loaded(bytes: &[u8]) -> bool {
    let Some(n) = bytes
        .strip_prefix(b"[llm-deepseek-")
        .and_then(|line| {
            line.strip_prefix(b"api-key]")
                .or_else(|| line.strip_prefix(b"account]"))
        })
        .and_then(|line| {
            line.strip_prefix(b" model listing from https://api.deepseek.com/models loaded ")
        })
        .and_then(|r| r.strip_suffix(b" model(s), skipped 0 row(s)\n"))
    else {
        return false;
    };
    (1..=4).contains(&n.len()) && n[0] != b'0' && n.iter().all(u8::is_ascii_digit)
}
#[cfg(test)]
#[test]
fn exact_model_catalog_notice() {
    let info = "[llm-deepseek-api-key] model listing from https://api.deepseek.com/models loaded 3 model(s), skipped 0 row(s)\n";
    assert_eq!(info.len(), 110);
    assert_eq!(classify(info.as_bytes()), Diagnostic::CatalogLoaded);
    let account = info.replace("api-key", "account");
    assert_eq!(classify(account.as_bytes()), Diagnostic::CatalogLoaded);
    for text in [
        info.repeat(2),
        info.trim_end().to_owned(),
        info.replace("loaded 3", "loaded 0"),
        info.replace("skipped 0", "skipped 1"),
        info.replace("api.deepseek.com", "localhost"),
        info.replace("api-key", "other"),
        format!("{info}error\n"),
    ] {
        assert_ne!(classify(text.as_bytes()), Diagnostic::CatalogLoaded)
    }
}
#[cfg(test)]
#[test]
fn grok_windows_sandbox_notice_is_informational() {
    let notice = "warning: sandbox could not be applied: this build has no sandbox enforcement for this platform; child processes only get proxy settings that refuse the network. The 'read-only' profile is not in effect.\ngrok: still waiting for Grok's background service to start (5s)\n";
    assert_eq!(classify(notice.as_bytes()), Diagnostic::None);
    assert_eq!(classify(b"sandbox denied write\n"), Diagnostic::Sandbox);
}
fn grok_windows_notice(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let mut saw = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line
            == "warning: sandbox could not be applied: this build has no sandbox enforcement for this platform; child processes only get proxy settings that refuse the network. The 'read-only' profile is not in effect."
            || line.starts_with("grok: still waiting for Grok's background service to start")
        {
            saw = true;
            continue;
        }
        return false;
    }
    saw
}
pub(super) fn classify(bytes: &[u8]) -> Diagnostic {
    if catalog_loaded(bytes) {
        return Diagnostic::CatalogLoaded;
    }
    if grok_windows_notice(bytes) {
        return Diagnostic::None;
    }
    let s = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    if s.is_empty() {
        Diagnostic::None
    } else if s.contains("unmanaged or modified skill preserved") || s.contains("review preserved")
    {
        Diagnostic::SkillConflict
    } else if s.contains("no package identity") {
        Diagnostic::PackageIdentity
    } else if [
        "authentication",
        "api key",
        "api_key",
        "login required",
        "not logged in",
        "invalid_grant",
        "token expired",
        "login expired",
        "401 unauthorized",
        "unauthenticated",
    ]
    .iter()
    .any(|x| s.contains(x))
    {
        Diagnostic::Authentication
    } else if ["timed out", "deadline exceeded", "etimedout"]
        .iter()
        .any(|marker| s.contains(marker))
    {
        Diagnostic::Timeout
    } else if [
        "network is unreachable",
        "network unreachable",
        "enetunreach",
        "econnreset",
        "econnrefused",
        "enotfound",
        "no such host",
        "connection reset",
        "connection refused",
        "os error 10051",
        "os error 10065",
    ]
    .iter()
    .any(|marker| s.contains(marker))
    {
        Diagnostic::Offline
    } else if s.contains("permission mode") || s.contains("permission preset") {
        Diagnostic::Permissions
    } else if s.contains("unexpected argument") || s.contains("usage:") {
        Diagnostic::Arguments
    } else if s.contains("sandbox") {
        Diagnostic::Sandbox
    } else if s.contains("experimentalwarning")
        || s.contains("deprecationwarning")
        || s.contains("(node:")
    {
        Diagnostic::RuntimeWarning
    } else if s.contains("provider")
        || s.contains("llm-")
        || s.contains("anthropic")
        || s.contains("retry")
    {
        Diagnostic::ProviderWarning
    } else if s.contains("spill") || s.contains("sqlite") || s.contains("enoent") {
        Diagnostic::StorageWarning
    } else {
        Diagnostic::Other
    }
}
fn drain(
    pipe: &mut io::PipeReader,
    buffer: Option<&mut Vec<u8>>,
    total: &mut usize,
    limit: usize,
) -> Result<bool> {
    let mut n = 0;
    if unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut n,
            null_mut(),
        )
    } == 0
    {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::BrokenPipe {
            return Ok(false);
        }
        return Err(e.into());
    }
    if n == 0 {
        return Ok(false);
    }
    let mut bytes = [0; 8192];
    let len = pipe.read(&mut bytes[..(n as usize).min(8192)])?;
    *total += len;
    if *total > limit {
        return Err("excessive output".into());
    }
    if let Some(b) = buffer {
        b.extend_from_slice(&bytes[..len])
    }
    Ok(len > 0)
}
#[derive(Debug)]
pub(super) struct ClosedInput(pub u32, pub Diagnostic);
impl std::fmt::Display for ClosedInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "input closed exit={} diagnostic={:?}", self.0, self.1)
    }
}
impl std::error::Error for ClosedInput {}
#[derive(Debug)]
pub(super) struct Interrupted(pub Launch, pub bool);
impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("interrupted")
    }
}
impl std::error::Error for Interrupted {}
impl Run<'_> {
    pub fn execute(
        self,
        record: impl FnOnce(Launch) -> Result<()>,
        live: impl Fn() -> bool,
    ) -> Result<Output> {
        self.observed(record, live, || Ok(()), None)
    }
    // A single Codex JSONL tool event can contain several MB of build output.
    pub(super) fn development_turn(
        self,
        record: impl FnOnce(Launch) -> Result<()>,
        live: impl Fn() -> bool,
    ) -> Result<Output> {
        self.create_child(record, live, || Ok(()), None, None, 8 * 1024 * 1024)
    }
    pub(super) fn observed(
        self,
        record: impl FnOnce(Launch) -> Result<()>,
        live: impl Fn() -> bool,
        running: impl FnOnce() -> Result<()>,
        approval: Option<dsh_env::LocalInput>,
    ) -> Result<Output> {
        self.create_child(record, live, running, None, approval, 1024 * 1024)
    }
    fn launch(
        self,
        record: impl FnOnce(Launch) -> Result<()>,
        live: impl Fn() -> bool,
        running: impl FnOnce() -> Result<()>,
        isolation: Option<&wumode_file_worker::RuntimeProbe>,
    ) -> Result<Output> {
        self.create_child(record, live, running, isolation, None, 1024 * 1024)
    }
    fn create_child(
        self,
        record: impl FnOnce(Launch) -> Result<()>,
        live: impl Fn() -> bool,
        running: impl FnOnce() -> Result<()>,
        isolation: Option<&wumode_file_worker::RuntimeProbe>,
        approval: Option<dsh_env::LocalInput>,
        stdout_limit: usize,
    ) -> Result<Output> {
        if approval.is_some()
            && (!self.single_process
                || isolation.is_some()
                || !self.image.ends_with("DeepSeek Harness.exe")
                || !self.args.ends_with(super::harness::native::DSH_ARGS)
                || !super::harness::native::approved_input(super::Tool::Dsh, self.input))
        {
            return Err("wrong transfer target".into());
        }
        if !live()
            || self.input.len() > stdin_limit(self.image, self.args)
            || !self.cwd.is_absolute()
            || !self.image.is_absolute()
        {
            return Err("invalid or revoked".into());
        }
        let mut cmd = String::new();
        for arg in std::iter::once(self.image.to_str().ok_or("invalid image")?)
            .chain(self.args.iter().copied())
        {
            if arg.contains(['"', '\0', '\r', '\n']) || arg.ends_with('\\') {
                return Err("invalid fixed argument".into());
            }
            if !cmd.is_empty() {
                cmd.push(' ')
            }
            cmd.push('"');
            cmd.push_str(arg);
            cmd.push('"')
        }
        let mut cmd = wide(cmd);
        let job = OwnedJob::new(self.single_process)?;
        let (stdin, mut send) = io::pipe()?;
        let (mut output, stdout) = io::pipe()?;
        let (mut diagnostic, stderr) = io::pipe()?;
        let handles = [
            stdin.as_raw_handle(),
            stdout.as_raw_handle(),
            stderr.as_raw_handle(),
        ];
        let jobs = [job.0.as_raw_handle()];
        let child_policy = PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;
        let count = 2 + u32::from(self.single_process);
        let caps = isolation.map(|i| i.capabilities());
        let policy=windows_sys::Win32::System::WindowsProgramming::PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT;
        let count = count + 2 * u32::from(caps.is_some());
        let mut attrs = Attributes::new(count)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of_val(&startup) as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        startup.StartupInfo.hStdError = handles[2];
        let mut pi = PROCESS_INFORMATION::default();
        unsafe {
            for h in handles {
                ok(SetHandleInformation(
                    h,
                    HANDLE_FLAG_INHERIT,
                    HANDLE_FLAG_INHERIT,
                ))?
            }
            attrs.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
            attrs.add(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
            if let Some(caps) = &caps {
                if !self.single_process {
                    return Err("single process required".into());
                }
                attrs.add(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, caps)?;
                attrs.add(
                    PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
                    &policy,
                )?;
            }
            if self.single_process {
                attrs.add(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &child_policy)?;
            }
            startup.lpAttributeList = attrs.0.as_mut_ptr().cast();
            // A hidden console can create an additional console host. For
            // strict jobs only inherited pipes are needed.
            let console = if self.single_process {
                DETACHED_PROCESS
            } else {
                CREATE_NO_WINDOW
            };
            if !live() {
                return Err("withdrawn".into());
            }
            let env = dsh_env::Block::create(self.env, approval)?;
            ok(CreateProcessW(
                wide(self.image).as_ptr(),
                cmd.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_SUSPENDED
                    | console
                    | CREATE_UNICODE_ENVIRONMENT
                    | EXTENDED_STARTUPINFO_PRESENT,
                env.ptr().cast(),
                wide(self.cwd).as_ptr(),
                &startup.StartupInfo,
                &mut pi,
            ))?;
        }
        let process = unsafe { OwnedHandle::from_raw_handle(pi.hProcess) };
        let thread = unsafe { OwnedHandle::from_raw_handle(pi.hThread) };
        drop(attrs);
        drop((stdin, stdout, stderr));
        let result = (|| -> Result<Output> {
            let h = process.as_raw_handle();
            let id = identity(h, jobs[0], pi.dwProcessId, self.image)?;
            if let Some(i) = isolation
                && i.check(&process, &job.0)? != id.created
            {
                return Err("unbound LPAC".into());
            }
            if self.single_process {
                let mut policy = PROCESS_MITIGATION_CHILD_PROCESS_POLICY::default();
                unsafe {
                    ok(GetProcessMitigationPolicy(
                        h,
                        ProcessChildProcessPolicy,
                        std::ptr::from_mut(&mut policy).cast(),
                        size_of_val(&policy),
                    ))?;
                    if policy.Anonymous.Flags != PROCESS_CREATION_CHILD_PROCESS_RESTRICTED {
                        return Err("unconfirmed child restriction".into());
                    }
                }
            }
            record(id)?;
            if !live() || identity(h, jobs[0], pi.dwProcessId, self.image)? != id {
                return Err("launch veto".into());
            }
            if unsafe { ResumeThread(thread.as_raw_handle()) } != 1 {
                return Err("failed to resume".into());
            }
            let start = Instant::now();
            if !live() {
                return Err("revoked".into());
            }
            if let Err(e) = running() {
                if !live() {
                    return Err(Interrupted(id, false).into());
                }
                return Err(e);
            }
            if !live() {
                return Err(Interrupted(id, false).into());
            }
            // Drain classification only after an early exit. A partial write
            // must never turn into a successful result, even with exit zero.
            // Ticket instructions can exceed a pipe buffer. Keep supervising the job
            // while writing, including when a child exits without consuming stdin.
            let (closed, writer) = if self.input.len() > 2048 {
                let input = self.input.to_owned();
                (
                    false,
                    Some(std::thread::spawn(move || send.write_all(&input))),
                )
            } else {
                let closed = match send.write_all(self.input) {
                    Ok(()) => false,
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => true,
                    Err(e) => return Err(e.into()),
                };
                drop(send);
                (closed, None)
            };
            let mut stdout = Vec::new();
            let mut bytes = 0;
            let mut diagnostics = 0;
            let mut messages = Vec::new();
            loop {
                let timed_out = start.elapsed() > self.timeout;
                if !live() || timed_out {
                    // Give this job a short cooperative exit window.
                    if identity(h, jobs[0], pi.dwProcessId, self.image)? != id {
                        return Err("ownership changed".into());
                    }
                    unsafe {
                        WaitForSingleObject(h, 200);
                    }
                    // This typed interruption is only delivered if finish()
                    // below has verified that the owned job is empty.
                    return Err(Interrupted(id, timed_out).into());
                }
                let more = drain(&mut output, Some(&mut stdout), &mut bytes, stdout_limit)?
                    | drain(
                        &mut diagnostic,
                        Some(&mut messages),
                        &mut diagnostics,
                        1024 * 1024,
                    )?;
                if more {
                    continue;
                }
                match unsafe { WaitForSingleObject(h, 10) } {
                    WAIT_TIMEOUT => continue,
                    WAIT_OBJECT_0 => {
                        if job.active()? > 0 {
                            std::thread::sleep(Duration::from_millis(10));
                            continue;
                        }
                        if drain(&mut output, Some(&mut stdout), &mut bytes, stdout_limit)?
                            | drain(
                                &mut diagnostic,
                                Some(&mut messages),
                                &mut diagnostics,
                                1024 * 1024,
                            )?
                        {
                            continue;
                        }
                        let mut code = 0;
                        unsafe { ok(GetExitCodeProcess(h, &mut code))? }
                        if !live() {
                            return Err("late result".into());
                        }
                        if closed || writer.is_some_and(|w| !matches!(w.join(), Ok(Ok(())))) {
                            return Err(ClosedInput(code, classify(&messages)).into());
                        }
                        // This pinned release prints its help to stderr. Keep
                        // only a capability verdict and discard the text.
                        let agy_flags = self.args == ["--help"]
                            && self.image.ends_with("agy.exe")
                            && [
                                "--input-format",
                                "--output-format",
                                "--sandbox",
                                "--disable-slash-commands",
                                "--print-timeout",
                            ]
                            .iter()
                            .all(|flag| String::from_utf8_lossy(&messages).contains(flag));
                        let help = format!(
                            "{}{}",
                            String::from_utf8_lossy(&stdout),
                            String::from_utf8_lossy(&messages)
                        );
                        let grok_flags = self.args == ["--help"]
                            && self.image.ends_with("grok.exe")
                            && [
                                "--prompt-file",
                                "--output-format",
                                "--permission-mode",
                                "--sandbox",
                                "--disable-web-search",
                                "--no-subagents",
                                "--resume",
                            ]
                            .iter()
                            .all(|flag| help.contains(flag));
                        let codebuddy_flags = self.args.len() == 2
                            && self.args[0].ends_with("codebuddy")
                            && self.args[1] == "--help"
                            && self.image.ends_with("node.exe")
                            && [
                                "--print",
                                "--output-format",
                                "--session-id",
                                "--permission-mode",
                                "--resume",
                            ]
                            .iter()
                            .all(|flag| help.contains(flag));
                        return Ok(Output {
                            agy_flags,
                            grok_flags,
                            codebuddy_flags,
                            code,
                            stdout,
                            diagnostics,
                            diagnostic: classify(&messages),
                        });
                    }
                    _ => return Err("unknown process status".into()),
                }
            }
        })();
        job.finish()?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture() {
        if crate::names::env_var_os("WUMODE_JOB_FIXTURE", "WITCHUP_JOB_FIXTURE").is_none() {
            return;
        }
        let mut input = String::new();
        io::stdin().read_to_string(&mut input).unwrap();
        eprintln!("diagnostics-only");
        match input.as_str() {
            "block" => std::thread::sleep(Duration::from_secs(8)),
            "tool-event" => print!("{}", "a".repeat(2 * 1024 * 1024)),
            "overflow" => print!("{}", "a".repeat(1024 * 1024 + 1)),
            "ok" => println!("received"),
            "child" => {
                let attempt = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--list"])
                    .output();
                let error = attempt.unwrap_err();
                println!("child refused {:?}", error.raw_os_error());
                assert_eq!(
                    error.raw_os_error(),
                    Some(ERROR_CHILD_PROCESS_BLOCKED as i32)
                );
            }
            _ => panic!(),
        }
    }
    #[test]
    fn cancellation_keeps_independent_same_image_peer_responsive() -> Result<()> {
        use std::{
            cell::Cell,
            process::{Command, Stdio},
        };
        let cwd = tempfile::tempdir()?;
        let exe = std::env::current_exe()?;
        let mut env = environment(cwd.path())?;
        env.insert("WUMODE_JOB_FIXTURE".into(), "1".into());
        let args = ["--exact", "tools::process::tests::fixture", "--nocapture"];
        let mut peer = Command::new(&exe)
            .env_clear()
            .envs(&env)
            .current_dir(cwd.path())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let receipt = Cell::new(None);
        let started = Cell::new(None::<Instant>);
        let lost = Run {
            single_process: true,
            image: &exe,
            args: &args,
            input: b"block",
            env,
            cwd: cwd.path(),
            timeout: Duration::from_secs(5),
        }
        .observed(
            |launch| {
                assert_ne!(launch.pid, peer.id());
                receipt.set(Some(launch));
                Ok(())
            },
            || {
                started
                    .get()
                    .is_none_or(|t| t.elapsed() < Duration::from_millis(250))
            },
            || {
                assert!(receipt.get().is_some());
                started.set(Some(Instant::now()));
                Ok(())
            },
            None,
        )
        .err()
        .ok_or("cancellation lost")?;
        assert!(started.get().is_some());
        let cancelled = lost
            .downcast_ref::<Interrupted>()
            .ok_or("unconfirmed stop")?;
        assert!(!cancelled.1 && Some(cancelled.0) == receipt.get());
        assert!(peer.try_wait()?.is_none());
        peer.stdin.take().unwrap().write_all(b"ok")?;
        let reply = peer.wait_with_output()?;
        assert!(reply.status.success() && String::from_utf8(reply.stdout)?.contains("received"));
        Ok(())
    }
    #[test]
    fn suspended_and_bounded() -> Result<()> {
        let cwd = tempfile::tempdir()?;
        let exe = std::env::current_exe()?;
        let mut env = environment(cwd.path())?;
        env.insert("WUMODE_JOB_FIXTURE".into(), "1".into());
        let run = |input, ms| Run {
            single_process: true,
            image: &exe,
            args: &["--exact", "tools::process::tests::fixture", "--nocapture"],
            input,
            env: env.clone(),
            cwd: cwd.path(),
            timeout: Duration::from_millis(ms),
        };
        let out = run(b"ok", 5000).execute(
            |id| {
                assert!(id.pid > 0 && id.created > 0);
                Ok(())
            },
            || true,
        )?;
        assert_eq!(
            out.code, 0,
            "synthetic exit {:#x} diagnostics {}",
            out.code, out.diagnostics
        );
        let s = String::from_utf8(out.stdout)?;
        assert!(
            s.contains("received")
                && !s.contains("diagnostics-only")
                && out.diagnostics > 0
                && out.code == 0
        );
        let denied = run(b"child", 5000).execute(|_| Ok(()), || true)?;
        let output = String::from_utf8(denied.stdout)?;
        assert_eq!(denied.code, 0, "{output}");
        assert!(output.contains("child refused"));
        let large = run(b"tool-event", 10000).development_turn(|_| Ok(()), || true)?;
        assert!(large.stdout.len() >= 2 * 1024 * 1024);
        let err = run(b"overflow", 5000)
            .execute(|_| Ok(()), || true)
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "excessive output");
        let err = run(b"block", 100)
            .execute(|_| Ok(()), || true)
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "interrupted");
        assert!(err.downcast_ref::<Interrupted>().is_some_and(|stop| stop.1));
        let live = std::cell::Cell::new(true);
        let err = run(b"ok", 5000)
            .execute(
                |_| {
                    live.set(false);
                    Ok(())
                },
                || live.get(),
            )
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "launch veto");
        assert!(
            run(b"ok", 5000)
                .execute(|_| Err("receipt".into()), || true)
                .is_err()
        );
        assert!(run(&[0; 2049], 100).execute(|_| panic!(), || true).is_err());
        Ok(())
    }
    #[test]
    fn hosted_turns_accept_ticket_sized_prompts() {
        let dsh = Path::new(r"C:\Program Files\DeepSeek Harness\DeepSeek Harness.exe");
        let agy = Path::new(r"C:\Users\dev\AppData\Local\agy\bin\agy.exe");
        let grok = Path::new(r"C:\Users\dev\.grok\bin\grok.exe");
        let codex = Path::new(r"C:\Users\dev\AppData\Local\OpenAI\Codex\bin\codex.exe");
        let client = Path::new(r"C:\Users\dev\.local\bin\wumode.exe");
        let other = Path::new(r"C:\Users\dev\tool.exe");
        assert_eq!(
            stdin_limit(
                dsh,
                &[
                    "--profile",
                    "headless",
                    "--permission-mode",
                    "read-only",
                    "-"
                ]
            ),
            131072
        );
        assert_eq!(
            stdin_limit(
                dsh,
                &[
                    "--profile",
                    "headless",
                    "--permission-mode",
                    "workspace-write",
                    "-"
                ]
            ),
            131072
        );
        assert_eq!(
            stdin_limit(
                agy,
                &[
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--sandbox"
                ]
            ),
            131072
        );
        assert_eq!(
            stdin_limit(
                codex,
                &["exec", "--ephemeral", "--sandbox", "read-only", "-"]
            ),
            65536
        );
        assert_eq!(
            stdin_limit(codex, &["exec", "--sandbox", "workspace-write", "-"]),
            65536
        );
        assert_eq!(stdin_limit(client, &["complete"]), 65536);
        assert_eq!(stdin_limit(grok, &["--prompt-file", "prompt.txt"]), 2048);
        assert_eq!(stdin_limit(agy, &["--help"]), 2048);
        assert_eq!(stdin_limit(other, &["exec"]), 2048);
        assert!(stdin_limit(dsh, &["--profile", "headless", "-"]) > 8637);
        assert!(
            stdin_limit(
                agy,
                &[
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json"
                ]
            ) > 8637
        );
    }
    #[test]
    fn hosted_environment_omits_session_and_device_secrets() -> Result<()> {
        let home = tempfile::tempdir()?;
        let env = environment(home.path())?;
        for key in [
            "CODEX_THREAD_ID",
            "WITCHUP_SESSION_ID",
            "WUMODE_SESSION_ID",
            "ANTIGRAVITY_CONVERSATION_ID",
            "DSH_SESSION_ID",
            "WITCHUP_DSH_SESSION",
            "WUMODE_DSH_SESSION",
            "DEEPSEEK_API_KEY",
        ] {
            assert!(!env.contains_key(key), "{key}");
        }
        assert_eq!(
            env.keys().cloned().collect::<Vec<_>>(),
            [
                "APPDATA",
                "LOCALAPPDATA",
                "PATH",
                "PROGRAMDATA",
                "SYSTEMROOT",
                "TEMP",
                "TMP",
                "USERPROFILE",
                "WINDIR"
            ]
        );
        Ok(())
    }
}
