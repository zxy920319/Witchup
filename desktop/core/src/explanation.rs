//! Ephemeral read-only explanation of one selected object. No storage,
//! provider discovery, tool callbacks or execution privileges.
use crate::Result;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

pub mod local;
type Id = [u8; 16];
/// Reported by the trusted provider adapter. A loopback address by itself is
/// never evidence of local processing. No key material or URL enters the UI.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    VerifiedLocal,
    External(Id),
    Unknown,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Authentication {
    NoKeyRequired,
    ProtectedReference(Id),
    Missing,
    HarnessLogin,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Explain,
    TicketReview,
    DelegatedRun,
}
#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Codex,
    Dsh,
    Agy,
    Grok,
    Codebuddy,
    OpenAiCompatible,
    Ollama,
}
/// Opaque identifiers refer to native configuration revisions. Changes to
/// the route, account or model require a new selection even on the same host.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ModelRoute {
    pub endpoint: Id,
    pub model: Id,
    pub protocol: Protocol,
    pub purpose: Purpose,
    pub authentication: Authentication,
    pub destination: Destination,
    pub approved_external: Option<Id>,
    pub revision: u64,
}
impl ModelRoute {
    fn check(self) -> Result<()> {
        if self.purpose != Purpose::Explain {
            return Err("wrong model purpose".into());
        }
        if self.endpoint == [0; 16] || self.model == [0; 16] || self.revision == 0 {
            return Err("unverified model configuration".into());
        }
        match self.authentication {
            Authentication::Missing => return Err("model credential missing".into()),
            Authentication::HarnessLogin => {
                return Err("tool login cannot authorize explanations".into());
            }
            Authentication::ProtectedReference(id) if id == [0; 16] => {
                return Err("invalid key reference".into());
            }
            _ => {}
        }
        match self.destination {
            Destination::Unknown => Err("model destination unverified".into()),
            Destination::External(id) if id == [0; 16] || Some(id) != self.approved_external => {
                Err("model egress denied".into())
            }
            _ => Ok(()),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Home,
    Vault,
}
/// Resolved by the trusted host on selection and again before and after
/// inference. The provider receives only the typed evidence and the dialogue.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub source: Source,
    pub device: Id,
    pub project: Id,
    pub target: Id,
    pub repository: Option<Id>,
    pub provider: Id,
    pub route: ModelRoute,
    pub grant: Id,
}
#[derive(Clone, Copy, serde::Serialize, PartialEq)]
pub enum Facts {
    SpaceItem {files:u64,bytes:u64,folder:bool},
    Inventory {
        files: u64,
        bytes: u64,
        allocated: Option<u64>,
        excluded: u64,
        links: u64,
        offline: u64,
        errors: u64,
    },
    Cpu {
        samples: u32,
        latest: f64,
        median: f64,
        peak: f64,
    },
    Sensor {
        unit: &'static str,
        samples: u32,
        latest: f64,
        median: f64,
        peak: f64,
        age_seconds: u64,
    },
    Device {
        authorized: u8,
        recent: u8,
        historical: u8,
    },
    Repository {
        conflicts: u32,
        staged: u32,
        ahead: Option<u32>,
        behind: Option<u32>,
    },
}
impl Facts {
    fn valid(self, key: Selection) -> bool {
        if [key.device, key.project, key.target, key.provider, key.grant].contains(&[0; 16])
            || key.repository == Some([0; 16])
        {
            return false;
        }
        match self {
            Self::Cpu {
                samples,
                latest,
                median,
                peak,
            } => {
                key.source == Source::Home
                    && key.repository.is_none()
                    && (3..=3000).contains(&samples)
                    && [latest, median, peak]
                        .into_iter()
                        .all(|v| (0.0..=100.0).contains(&v) && v <= peak)
            }
            Self::Sensor {
                unit,
                samples,
                latest,
                median,
                peak,
                age_seconds,
            } => {
                key.source == Source::Home
                    && key.repository.is_none()
                    && (1..=3000).contains(&samples)
                    && age_seconds <= 86400
                    && matches!(unit, "%" | "°C" | "W" | "kWh" | "B" | "MiB" | "ms")
                    && [latest, median, peak].into_iter().all(|v| {
                        v.is_finite() && v <= peak && (unit != "%" || (0.0..=100.0).contains(&v))
                    })
            }
            Self::Device {
                authorized,
                recent,
                historical,
            } => {
                key.source == Source::Home
                    && key.repository.is_none()
                    && (1..=16).contains(&authorized)
                    && (1..=authorized).contains(&recent.saturating_add(historical))
            }
            Self::SpaceItem{files,..} | Self::Inventory { files, .. } => {
                key.source == Source::Vault && key.repository.is_none() && files > 0
            }
            Self::Repository { .. } => key.source == Source::Vault && key.repository.is_some(),
        }
    }
}
#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub decision: String,
    pub evidence: String,
    pub limits: String,
    pub next: String,
}
impl Assessment {
    pub(crate) fn valid(&self) -> bool {
        [&self.decision, &self.evidence, &self.limits, &self.next]
            .into_iter()
            .all(|v| !v.trim().is_empty() && v.encode_utf16().count() <= 500)
    }
}
#[derive(Clone)]
pub struct Exchange {
    pub question: String,
    pub answer: Assessment,
}
#[derive(Clone, Copy)]
pub struct Input<'a> {
    pub facts: Facts,
    pub history: &'a VecDeque<Exchange>,
    pub question: &'a str,
}
struct Context {
    facts: Facts,
    history: VecDeque<Exchange>,
    busy: bool,
}
/// Created only after explicit selection. Closing or switching permanently
/// invalidates this object. A fresh selection always starts empty.
pub struct Explanation {
    key: Selection,
    until: Instant,
    state: Arc<Mutex<Option<Context>>>,
    close: mpsc::Sender<()>,
}
impl Explanation {
    pub fn select(
        key: Selection,
        facts: Facts,
        captured: Instant,
        grant_deadline: Instant,
    ) -> Result<Self> {
        let now = Instant::now();
        key.route.check()?;
        if !facts.valid(key) || captured > now {
            return Err("invalid selection".into());
        }
        let until = grant_deadline.min(captured + Duration::from_secs(600));
        if until <= now {
            return Err("expired".into());
        }
        let state = Arc::new(Mutex::new(Some(Context {
            facts,
            history: VecDeque::new(),
            busy: false,
        })));
        let expiry = Arc::clone(&state);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("explanation-expiry".into())
            .spawn(move || {
                let _ = rx.recv_timeout(until.saturating_duration_since(Instant::now()));
                if let Ok(mut slot) = expiry.lock() {
                    *slot = None;
                }
            })?;
        Ok(Self {
            key,
            until,
            state,
            close: tx,
        })
    }
    pub fn clear(&self) {
        if let Ok(mut slot) = self.state.lock() {
            *slot = None;
        }
        let _ = self.close.send(());
    }
    fn check(&self, current: Option<Selection>) -> Result<()> {
        if let Some(selected) = current
            && let Err(e) = selected.route.check()
        {
            self.clear();
            return Err(e);
        }
        if current != Some(self.key) || Instant::now() >= self.until {
            self.clear();
            return Err("expired or changed".into());
        }
        if self.state.lock().map_err(|_| "closed")?.is_none() {
            return Err("closed".into());
        }
        Ok(())
    }
    /// Without an explicit per-message review, only verified local processing
    /// is permitted. An external route approval alone cannot send dialogue.
    pub fn ask(
        &self,
        question: &str,
        current: impl Fn() -> Option<Selection>,
        infer: impl FnOnce(Input<'_>) -> Result<Assessment>,
    ) -> Result<Assessment> {
        self.ask_reviewed(
            question,
            current,
            |key, _, _| matches!(key.route.destination, Destination::VerifiedLocal),
            infer,
        )
    }

    /// A trusted native host must show the precise selection, contents and
    /// deadline and obtain a fresh decision. No flag is retained for retries.
    pub fn ask_reviewed(
        &self,
        question: &str,
        current: impl Fn() -> Option<Selection>,
        review: impl FnOnce(Selection, Input<'_>, Instant) -> bool,
        infer: impl FnOnce(Input<'_>) -> Result<Assessment>,
    ) -> Result<Assessment> {
        self.check(current())?;
        if question.trim().is_empty() || question.encode_utf16().count() > 600 {
            return Err("invalid question".into());
        }
        let (facts, history) = {
            let mut slot = self.state.lock().map_err(|_| "closed")?;
            let context = slot.as_mut().ok_or("closed")?;
            if context.busy {
                return Err("pending".into());
            }
            context.busy = true;
            (context.facts, context.history.clone())
        };
        // Do not hold the state lock during provider I/O. Revocation and
        // close can discard the context while a request is outstanding.
        self.check(current())?;
        let input = Input {
            facts,
            history: &history,
            question,
        };
        let approved = review(self.key, input, self.until);
        // The user can switch devices, withdraw consent or close the view
        // while the native confirmation is open. Never hold the lock there.
        self.check(current())?;
        if !approved {
            let mut slot = self.state.lock().map_err(|_| "closed")?;
            slot.as_mut().ok_or("closed")?.busy = false;
            return Err("message not approved".into());
        }
        let answer = infer(input);
        self.check(current())?;
        let mut slot = self.state.lock().map_err(|_| "closed")?;
        let context = slot.as_mut().ok_or("closed")?;
        context.busy = false;
        let answer = answer.map_err(|_| "provider unavailable")?;
        if !answer.valid() || Instant::now() >= self.until {
            return Err("invalid or late reply".into());
        }
        if context.history.len() == 3 {
            context.history.pop_front();
        }
        context.history.push_back(Exchange {
            question: question.to_owned(),
            answer: answer.clone(),
        });
        Ok(answer)
    }
}
impl Drop for Explanation {
    fn drop(&mut self) {
        self.clear()
    }
}
