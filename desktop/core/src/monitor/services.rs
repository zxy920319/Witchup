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
    error: Option<i32>,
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

fn query(manager: &Handle, name: &str, manager_error: Option<i32>) -> Result<State, Option<i32>> {
    if manager.0.is_null() {
        return Err(manager_error);
    }
    let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
    let service = Handle(unsafe { OpenServiceW(manager.0, wide.as_ptr(), SERVICE_QUERY_STATUS) });
    if service.0.is_null() {
        return Err(std::io::Error::last_os_error().raw_os_error());
    }
    let mut status = SERVICE_STATUS::default();
    if unsafe { QueryServiceStatus(service.0, &mut status) } == 0 {
        return Err(std::io::Error::last_os_error().raw_os_error());
    }
    Ok(match status.dwCurrentState {
        SERVICE_RUNNING => State::Running,
        SERVICE_STOPPED => State::Stopped,
        SERVICE_START_PENDING => State::Starting,
        SERVICE_STOP_PENDING => State::Stopping,
        SERVICE_PAUSED => State::Paused,
        _ => State::Unknown,
    })
}
impl Services {
    pub fn sample() -> Option<Self> {
        let manager = Handle(unsafe {
            OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT)
        });
        let manager_error = std::io::Error::last_os_error().raw_os_error();
        let items = ["EventLog", "WSearch", "wuauserv"].map(|name| {
            let result = query(&manager, name, manager_error);
            Service {
                name,
                state: result.unwrap_or(State::Unknown),
                error: result.err().flatten(),
            }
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
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

// A blocked SCM call cannot be cancelled. Bound outstanding workers across
// grants, and retire each receiver independently on timeout or revocation.
static WORKERS: AtomicUsize = AtomicUsize::new(0);
struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, Ordering::Relaxed);
    }
}
const TIMEOUT: Duration = Duration::from_secs(8);
#[derive(Default)]
pub(super) struct Poll {
    last: Option<Services>,
    requested: Option<Instant>,
    pending: Option<mpsc::Receiver<(Instant, Services)>>,
    pub(super) sequence: u64,
    pub(super) status: &'static str,
}
impl Poll {
    #[cfg(test)]
    pub(super) fn requested(&self) -> bool {
        self.requested.is_some()
    }

    pub(super) fn refresh(&mut self, now: Instant, generation: u64) -> u64 {
        if self.pending.is_some() {
            return self.sequence;
        }
        self.requested = Some(now);
        self.sequence += 1;
        let active = WORKERS.fetch_add(1, Ordering::Relaxed);
        let slot = Slot;
        if active >= 3 {
            self.status = "busy";
            return self.sequence;
        }
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("service-status".into())
            .spawn(move || {
                let _slot = slot;
                if let Some(mut sample) = Services::sample() {
                    sample.generation = generation;
                    let _ = tx.send((Instant::now(), sample));
                }
            })
            .is_ok()
        {
            self.pending = Some(rx);
            self.status = "pending";
        } else {
            self.status = "spawn_failed";
        }
        self.sequence
    }
    pub fn latest(&mut self, now: Instant, generation: u64) -> Option<Services> {
        if let Some(rx) = &self.pending {
            let started = self.requested.unwrap_or(now);
            self.status = match rx.try_recv() {
                Ok((done, data))
                    if done.saturating_duration_since(started) < TIMEOUT
                        && data.generation == generation =>
                {
                    self.last = Some(data);
                    "complete"
                }
                Err(mpsc::TryRecvError::Disconnected) => "failed",
                Err(mpsc::TryRecvError::Empty)
                    if now.saturating_duration_since(started) < TIMEOUT =>
                {
                    return self.last;
                }
                _ => "timeout",
            };
            self.pending = None;
        }
        if self
            .requested
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(15))
        {
            self.refresh(now, generation);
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
        assert!(
            tx.send((Instant::now(), Services::sample().unwrap()))
                .is_err()
        );
    }
    #[test]
    fn hung_query_expires_without_blocking_and_retries() {
        let now = Instant::now();
        let (tx, rx) = mpsc::channel();
        let mut sample = Services::sample().unwrap();
        sample.generation = 7;
        let mut poll = Poll {
            requested: Some(now),
            pending: Some(rx),
            last: Some(sample),
            sequence: 1,
            ..Default::default()
        };
        assert!(poll.latest(now + TIMEOUT, 7).is_some());
        assert_eq!(poll.status, "timeout");
        assert!(tx.send((now, sample)).is_err());
        poll.latest(now + Duration::from_secs(15), 7);
        assert_eq!(poll.sequence, 2);
        assert_eq!(poll.status, "pending");
        let (new_tx, new_rx) = mpsc::channel();
        poll.pending = Some(new_rx);
        sample.at_ms += 100;
        new_tx
            .send((now + Duration::from_secs(16), sample))
            .unwrap();
        assert_eq!(
            poll.latest(now + Duration::from_secs(17), 7).unwrap().at_ms,
            sample.at_ms
        );
        assert_eq!(poll.status, "complete");
    }
    #[test]
    fn unavailable_manager_is_not_stopped() {
        assert_eq!(
            query(&Handle(std::ptr::null_mut()), "EventLog", Some(5)),
            Err(Some(5))
        );
        let sample = Services::sample().unwrap();
        println!("{:?}", sample.items);
        assert!(sample.items.iter().all(|s| !s.name.is_empty()));
    }
}
