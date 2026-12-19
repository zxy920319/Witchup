//! Fixed local service queries. No process arguments, network probes or controls.
use super::{Serialize, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::System::Services::*;

#[derive(Clone, Copy, Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
enum State {
    Running,
    Stopped,
    Starting,
    Stopping,
    Paused,
    Unknown,
}

#[derive(Clone, Copy, Serialize, Debug)]
struct Service {
    name: &'static str,
    state: State,
}

#[derive(Clone, Copy, Serialize, Debug)]
pub struct Services {
    device: &'static str,
    generation: u64,
    source: &'static str,
    at_ms: u64,
    ttl_ms: u64,
    items: [Service; 3],
    listeners: [super::listeners::Listener; 2],
}

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseServiceHandle(self.0);
            }
        }
    }
}

fn query(manager: &Handle, name: &str) -> State {
    if manager.0.is_null() {
        return State::Unknown;
    }
    let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
    let service = Handle(unsafe { OpenServiceW(manager.0, wide.as_ptr(), SERVICE_QUERY_STATUS) });
    if service.0.is_null() {
        return State::Unknown;
    }
    let mut status = SERVICE_STATUS::default();
    if unsafe { QueryServiceStatus(service.0, &mut status) } == 0 {
        return State::Unknown;
    }
    match status.dwCurrentState {
        SERVICE_RUNNING => State::Running,
        SERVICE_STOPPED => State::Stopped,
        SERVICE_START_PENDING => State::Starting,
        SERVICE_STOP_PENDING => State::Stopping,
        SERVICE_PAUSED => State::Paused,
        _ => State::Unknown,
    }
}
impl Services {
    pub fn sample() -> Option<Self> {
        let manager = Handle(unsafe {
            OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT)
        });
        let items = ["EventLog", "WSearch", "wuauserv"].map(|name| Service {
            name,
            state: query(&manager, name),
        });
        Some(Self {
            listeners: super::listeners::sample(),
            device: "local",
            generation: 0,
            source: "Windows SCM",
            at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis()
                .try_into()
                .ok()?,
            ttl_ms: 45000,
            items,
        })
    }
}
// Never hold the monitor lock while waiting for the service manager. Each
// grant owns a separate channel, so revocation discards pending responses.
#[derive(Default)]
pub(super) struct Poll {
    last: Option<Services>,
    requested: Option<std::time::Instant>,
    pending: Option<std::sync::mpsc::Receiver<Services>>,
}
impl Poll {
    #[cfg(test)]
    pub(super) fn requested(&self) -> bool {
        self.requested.is_some()
    }
    pub fn latest(&mut self, now: std::time::Instant, generation: u64) -> Option<Services> {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(data) => self.last = Some(data),
                Err(std::sync::mpsc::TryRecvError::Empty) => return self.last,
                Err(_) => self.last = None,
            }
            self.pending = None;
        }
        if self
            .requested
            .is_none_or(|t| now.saturating_duration_since(t).as_secs() >= 15)
        {
            self.requested = Some(now);
            let (tx, rx) = std::sync::mpsc::channel();
            if std::thread::Builder::new()
                .name("service-status".into())
                .spawn(move || {
                    if let Some(mut sample) = Services::sample() {
                        sample.generation = generation;
                        let _ = tx.send(sample);
                    }
                })
                .is_ok()
            {
                self.pending = Some(rx);
            }
        }
        self.last
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_replies_do_not_cross_grants() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut poll = Poll {
            pending: Some(rx),
            ..Poll::default()
        };
        assert!(poll.latest(std::time::Instant::now(), 1).is_none());
        drop(poll);
        assert!(tx.send(Services::sample().unwrap()).is_err());
    }
    #[test]
    fn unavailable_manager_is_not_stopped() {
        assert_eq!(
            query(&Handle(std::ptr::null_mut()), "EventLog"),
            State::Unknown
        );
        let sample = Services::sample().unwrap();
        println!("{:?}", sample.items);
        assert!(sample.items.iter().all(|s| !s.name.is_empty()));
    }
}
