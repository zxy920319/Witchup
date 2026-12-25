//! Local registry and closed Windows adapters. No caller-supplied commands.
pub mod bridge;
pub mod docker;
pub mod environment;
mod events;
pub(crate) mod mobile;
pub mod harness;
pub mod onboarding;
pub mod package;
mod process;
pub mod proposal;
pub mod skill_sync;
use crate::{
    Result,
    scan::{local_directory, open, private},
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tool {
    Codex,
    Dsh,
    Claude,
    Gemini,
    Agy,
    OpenCode,
    Grok,
    Codebuddy,
}
pub const ALL: [Tool; 6] = [
    Tool::Codex,
    Tool::Dsh,
    Tool::Claude,
    Tool::Gemini,
    Tool::Agy,
    Tool::OpenCode,
];
impl Tool {
    /// Version reviewed for this adapter. This does not inspect a live installation.
    pub fn profile(self) -> Option<(&'static str, &'static str)> {
        match self {
            Tool::Codex => Some(("0.175.0", "Codex standalone")),
            Tool::Dsh => Some(("0.3.0-rc.5", "DeepSeek Harness")),
            Tool::Agy => Some(("1.5.26", "AGY bin")),
            Tool::Grok => Some(("2.0.25", "Grok bin")),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::Codex => "codex",
            Tool::Dsh => "dsh",
            Tool::Claude => "claude",
            Tool::Gemini => "gemini",
            Tool::Agy => "agy",
            Tool::OpenCode => "opencode",
            Tool::Grok => "grok",
            Tool::Codebuddy => "codebuddy",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    Disabled,
    Changed,
    WrapperUnverified,
    ProtocolUnverified,
    IsolationUnverified,
}
#[derive(PartialEq, Eq)]
struct Fingerprint {
    volume: u64,
    id: [u8; 16],
    hash: [u8; 32],
}
impl Fingerprint {
    fn read(path: &Path) -> Result<Self> {
        if !path.is_absolute()
            || path
                .components()
                .any(|c| private(&c.as_os_str().to_string_lossy()))
        {
            return Err("unapproved location".into());
        }
        let _dir = local_directory(path.parent().ok_or("no directory")?)?;
        let mut file: File = open(path, false)?;
        if file.metadata()?.len() > 512 * 1024 * 1024 || crate::scan::links(&file)? != 1 {
            return Err("unsupported image".into());
        }
        let mut info = FILE_ID_INFO::default();
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                std::ptr::from_mut(&mut info).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut h = Sha256::new();
        std::io::copy(&mut file, &mut h)?;
        Ok(Self {
            volume: info.VolumeSerialNumber,
            id: info.FileId.Identifier,
            hash: h.finalize().into(),
        })
    }
}
struct Entry {
    file: PathBuf,
    identity: Fingerprint,
    wrapper: bool,
    version: String,
    disabled: bool,
}
#[derive(Default)]
pub struct Registry(BTreeMap<Tool, Entry>, std::collections::BTreeSet<Tool>);
impl Registry {
    /// Host-selected, version-specific release. Never fall back from a
    /// custom registration or override a previous disable.
    pub fn reviewed(&self, tool: Tool, confirmed: bool) -> Result<package::Package> {
        if !confirmed || self.0.contains_key(&tool) || self.1.contains(&tool) {
            return Err("selection required".into());
        }
        package::Package::verify(tool)
    }
    /// Only the trusted host may register a confirmed native selection and an
    /// observed local version. Neither is accepted from a remote request.
    pub fn register(
        &mut self,
        tool: Tool,
        path: &Path,
        version: &str,
        confirmed: bool,
    ) -> Result<[u8; 32]> {
        if !confirmed
            || self.1.contains(&tool)
            || version.is_empty()
            || version.len() > 64
            || !version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
        {
            return Err("unconfirmed or invalid version".into());
        }
        let name = path
            .file_stem()
            .and_then(|n| n.to_str())
            .ok_or("invalid file")?;
        if !name.eq_ignore_ascii_case(tool.name()) {
            return Err("wrong executable".into());
        }
        let wrapper = match path
            .extension()
            .and_then(|v| v.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("exe") => false,
            Some("cmd" | "bat") => true,
            _ => return Err("unsupported launcher".into()),
        };
        let identity = Fingerprint::read(path)?;
        let hash = identity.hash;
        self.0.insert(
            tool,
            Entry {
                file: path.to_owned(),
                identity,
                wrapper,
                version: version.into(),
                disabled: false,
            },
        );
        Ok(hash)
    }
    pub fn selected(&self, tool: Tool) -> Option<&Path> {
        self.0.get(&tool).map(|entry| entry.file.as_path())
    }
    pub fn disable(&mut self, tool: Tool) {
        self.1.insert(tool);
        if let Some(e) = self.0.get_mut(&tool) {
            e.disabled = true
        }
    }
    pub fn check(&self, tool: Tool) -> Status {
        let Some(e) = self.0.get(&tool) else {
            return Status::Missing;
        };
        if e.disabled {
            return Status::Disabled;
        }
        if !Fingerprint::read(&e.file).is_ok_and(|f| f == e.identity) {
            return Status::Changed;
        }
        if e.wrapper {
            return Status::WrapperUnverified;
        }
        match (tool, e.version.as_str()) {
            (Tool::Codex, "0.175.0") | (Tool::Agy, "1.5.26") => Status::IsolationUnverified,
            _ => Status::ProtocolUnverified,
        }
    }
}

/// Synthetic normalized stream validation. Never parse native CLI data as
/// trusted facts. This fixture has no path to a launch or delivery decision.
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{BufRead, BufReader, Read},
    };
    #[test]
    fn registry_preserves_siblings() -> Result<()> {
        let tmp = tempfile::Builder::new().prefix("独立 工具 ").tempdir()?;
        let mut r = Registry::default();
        for t in ALL {
            assert_eq!(r.check(t), Status::Missing);
            let path = tmp.path().join(format!(
                "{}.{}",
                t.name(),
                if t == Tool::Dsh { "cmd" } else { "exe" }
            ));
            fs::write(&path, b"test bytes")?;
            assert!(r.register(t, &path, "1.0", false).is_err());
            assert!(r.register(t, &path, "1.0 --extra", true).is_err());
            r.register(t, &path, "future", true)?;
            assert_eq!(
                r.check(t),
                if t == Tool::Dsh {
                    Status::WrapperUnverified
                } else {
                    Status::ProtocolUnverified
                }
            );
        }
        for t in ALL {
            let before = ALL.map(|v| r.check(v));
            let p = r.0[&t].file.clone();
            fs::rename(&p, p.with_extension("old"))?;
            fs::write(&p, b"test bytes")?;
            assert_eq!(r.check(t), Status::Changed);
            r.register(t, &p, "future", true)?;
            fs::write(&p, b"changed")?;
            assert_eq!(r.check(t), Status::Changed);
            r.disable(t);
            assert_eq!(r.check(t), Status::Disabled);
            assert!(r.register(t, &p, "unknown", true).is_err());
            assert_eq!(r.check(t), Status::Disabled);
            for (i, sibling) in ALL.iter().enumerate() {
                if *sibling != t {
                    assert_eq!(r.check(*sibling), before[i])
                }
            }
        }
        Ok(())
    }
    #[test]
    fn custom_selection_is_bounded_and_does_not_follow_aliases() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("claude.exe");
        let mut registry = Registry::default();
        File::create(&path)?.set_len(512 * 1024 * 1024 + 1)?;
        assert!(
            registry
                .register(Tool::Claude, &path, "unknown", true)
                .is_err()
        );
        fs::write(&path, "fixture")?;
        fs::hard_link(&path, tmp.path().join("alias"))?;
        assert!(
            registry
                .register(Tool::Claude, &path, "unknown", true)
                .is_err()
        );
        assert_eq!(registry.selected(Tool::Claude), None);
        Ok(())
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Frame {
        seq: u32,
        kind: String,
    }
    #[derive(Debug, PartialEq)]
    enum Outcome {
        Unknown,
        Denied,
        Waiting,
        Partial,
        Observed,
    }
    fn replay(input: impl Read, terminal: &str, success: bool, effect: bool) -> Outcome {
        let mut reader = BufReader::with_capacity(2, input.take(4097));
        let mut size = 0;
        let mut next = 1;
        let mut finished = false;
        let mut last = Outcome::Unknown;
        loop {
            let mut line = Vec::new();
            let Ok(n) = reader.read_until(b'\n', &mut line) else {
                return Outcome::Unknown;
            };
            if n == 0 {
                break;
            }
            size += n;
            if size > 4096 || finished || !line.ends_with(b"\n") {
                return Outcome::Unknown;
            }
            let Ok(frame) = serde_json::from_slice::<Frame>(&line) else {
                return Outcome::Unknown;
            };
            if frame.seq != next {
                return Outcome::Unknown;
            }
            next += 1;
            match frame.kind.as_str() {
                "denied" | "error" => return Outcome::Denied,
                "waiting" => last = Outcome::Waiting,
                "progress" => last = Outcome::Partial,
                k if k == terminal => finished = true,
                _ => return Outcome::Unknown,
            }
        }
        if !finished {
            return last;
        }
        if success && effect {
            Outcome::Observed
        } else {
            Outcome::Unknown
        }
    }
    #[test]
    fn segmented_replays_fail_closed() {
        use Outcome::*;
        for end in [
            "turn.completed",
            "final",
            "result",
            "result",
            "result",
            "step_finish",
        ] {
            let ok = format!("{{\"seq\":1,\"kind\":\"{end}\"}}\n");
            for (bytes, success, effect, expected) in [
                (ok.as_str(), true, true, Observed),
                (ok.as_str(), false, true, Unknown),
                (ok.as_str(), true, false, Unknown),
                ("{\"seq\":1,\"kind\":\"denied\"}\n", true, true, Denied),
                ("{\"seq\":1,\"kind\":\"error\"}\n", false, false, Denied),
                ("{\"seq\":1,\"kind\":\"progress\"}\n", true, false, Partial),
                ("{\"seq\":1,\"kind\":\"waiting\"}\n", true, false, Waiting),
                ("{\"seq\":2,\"kind\":\"progress\"}\n", true, true, Unknown),
                ("{\"seq\":1,\"kind\":\"new\"}\n", true, true, Unknown),
                (
                    "{\"seq\":1,\"kind\":\"progress\",\"raw\":\"marker\"}\n",
                    true,
                    true,
                    Unknown,
                ),
                ("{", true, true, Unknown),
                (&ok.repeat(2), true, true, Unknown),
                (&"x".repeat(4097), true, true, Unknown),
            ] {
                assert_eq!(replay(bytes.as_bytes(), end, success, effect), expected)
            }
        }
    }
}
