//! Opt-in Windows aggregate counters. Desktop descendants require a separate
//! one-shot request. Observation gives no permission to manage an object.
use serde::Serialize;
mod archive;
mod counters;
mod listeners;
pub mod mqtt;
pub mod ollama;
mod performance;
mod services;
pub mod timeline;
pub mod tree;
use counters::{Network, Volume};
use services::Services;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
};

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Reading {
    pub generation: u64,
    pub device: &'static str,
    pub source: &'static str,
    pub at_ms: u64,
    pub ttl_ms: u64,
    pub cpu_percent: Option<f64>,
    pub available_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub process_count: Option<u32>,
    pub volume: Option<Volume>,
    pub receive_bps: Option<f64>,
    pub send_bps: Option<f64>,
    pub services: Option<Services>,
    pub service_status: &'static str,
    pub service_sequence: u64,
    pub performance: Option<performance::Sample>,
}
#[derive(Clone, Copy)]
struct Cpu {
    idle: u64,
    total: u64,
}
fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}
impl Cpu {
    fn sample() -> Option<Self> {
        let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        Some(Self {
            idle: ticks(idle),
            total: ticks(kernel).checked_add(ticks(user))?,
        })
    }
    fn since(self, old: Self) -> Option<f64> {
        let total = self.total.checked_sub(old.total)?;
        let idle = self.idle.checked_sub(old.idle)?;
        if total == 0 || idle > total {
            return None;
        }
        Some((total - idle) as f64 * 100.0 / total as f64)
    }
}
#[derive(Clone, Copy, Default, serde::Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub services: bool,
    pub performance: bool,
}

#[derive(Default)]
pub struct Local {
    reservation: Option<Instant>,
    sampling: std::sync::Weak<()>,
    scope: Scope,
    generation: u64,
    enabled: bool,
    previous: Option<Cpu>,
    cached: Option<(Instant, Reading)>,
    history: VecDeque<Reading>,
    timeline: timeline::Timeline,
    archive: Option<archive::Archive>,
    host_source: Option<archive::Source>,
    host_lease: Option<(String, mqtt::Broker)>,
    host_epoch: u64,
    host_checked: bool,
    host_session: Option<u64>,
    stop_host: Option<tokio::sync::oneshot::Sender<()>>,
    network: Option<Network>,
    services: services::Poll,
    performance: Option<performance::Sampler>,
    volume: Option<(Instant, Option<Volume>)>,
}
impl Local {
    pub fn start(&mut self) -> u64 {
        self.start_with(Scope {
            services: true,
            performance: true,
        })
    }
    pub fn start_with(&mut self, scope: Scope) -> u64 {
        self.stop();
        self.scope = scope;
        self.enabled = true;
        self.generation
    }
    /// A renderer must echo this number from a visible window before
    /// any foreground or tray probe may use the requested scopes.
    pub fn reserve(&mut self, scope: Scope) -> Option<u64> {
        if self.enabled {
            return None;
        }
        self.stop();
        self.scope = scope;
        self.reservation = Some(Instant::now() + Duration::from_secs(6));
        Some(self.generation)
    }
    pub fn confirm_read(&mut self, id: u64) -> bool {
        if self.generation != id {
            return false;
        }
        if let Some(deadline) = self.reservation.take() {
            if Instant::now() >= deadline {
                self.stop();
                return false;
            }
            self.enabled = true;
        }
        self.enabled
    }
    pub fn cancellable(&self) -> Option<u64> {
        (self.enabled || self.reservation.is_some()).then_some(self.generation)
    }
    pub fn stop(&mut self) {
        self.reservation = None;
        self.sampling = Default::default();
        self.scope = Scope::default();
        self.enabled = false;
        self.generation = self.generation.wrapping_add(1);
        self.previous = None;
        self.cached = None;
        self.history.clear();
        self.timeline = Default::default();
        self.host_source = None;
        self.host_epoch += 1;
        self.host_session = None;
        self.stop_host = None;
        self.network = None;
        self.services = services::Poll::default();
        self.performance = None;
        self.volume = None;
    }
    pub fn refresh_services(&mut self, id: u64) -> Option<u64> {
        if self.active() != Some(id) || !self.scope.services {
            return None;
        }
        Some(self.services.refresh(Instant::now(), id))
    }
    pub fn active(&self) -> Option<u64> {
        self.enabled.then_some(self.generation)
    }
    pub fn subscription(&self) -> Option<(u64, Scope)> {
        self.active().map(|id| (id, self.scope))
    }
    pub fn snapshot(&mut self, generation: u64) -> Option<Vec<Reading>> {
        self.read(generation)?;
        self.history(generation)
    }
    pub fn history(&self, generation: u64) -> Option<Vec<Reading>> {
        if self.active() != Some(generation) {
            return None;
        }
        Some(self.history.iter().copied().collect())
    }
    pub fn end(&mut self, generation: u64) {
        if generation == self.generation {
            self.stop()
        }
    }
    // The host must be able to revoke while Windows is answering a counter query.
    pub fn sample_shared(local: &Mutex<Self>, generation: u64) -> Option<Vec<Reading>> {
        Self::collect_shared(local, generation, Raw::collect)
    }

    fn collect_shared(
        local: &Mutex<Self>,
        generation: u64,
        collect: impl FnOnce(Instant, bool, &dyn Fn() -> bool) -> Option<Raw>,
    ) -> Option<Vec<Reading>> {
        let now = Instant::now();
        // The worker owns this token until return (including early errors).
        // A restart drops only the old generation's weak reference.
        let token = std::sync::Arc::new(());
        let volume_due = {
            let mut state = local.lock().ok()?;
            if state.active() != Some(generation) {
                return None;
            }
            if state.fresh(now) || state.sampling.upgrade().is_some() {
                return state.history(generation);
            }
            state.sampling = std::sync::Arc::downgrade(&token);
            state.volume_due(now)
        };
        let active = || local.lock().is_ok_and(|s| s.active() == Some(generation));
        let raw = collect(now, volume_due, &active)?;
        let mut state = local.lock().ok()?;
        if state.active() != Some(generation) {
            return None;
        }
        // A foreground request can overtake the last hidden-window sample.
        if !state.fresh(now) && now.elapsed() < SAMPLE_TTL {
            state.publish(generation, now, raw)?;
        }
        state.history(generation)
    }
    fn fresh(&self, now: Instant) -> bool {
        self.cached
            .is_some_and(|(then, _)| now.saturating_duration_since(then) < Duration::from_secs(1))
    }
    fn volume_due(&self, now: Instant) -> bool {
        self.volume
            .is_none_or(|(then, _)| now.saturating_duration_since(then) >= Duration::from_secs(30))
    }
    pub fn read(&mut self, generation: u64) -> Option<Reading> {
        if !self.enabled || generation != self.generation {
            return None;
        }
        let now = Instant::now();
        if self.fresh(now) {
            return self.cached.map(|(_, r)| r);
        }
        let raw = Raw::collect(now, self.volume_due(now), &|| true)?;
        if now.elapsed() >= SAMPLE_TTL {
            return None;
        }
        self.publish(generation, now, raw)
    }
}
const SAMPLE_TTL: Duration = Duration::from_secs(6);
struct Raw {
    at_ms: u64,
    current: Option<Cpu>,
    available_bytes: Option<u64>,
    total_bytes: Option<u64>,
    process_count: Option<u32>,
    network: Option<Network>,
    volume: Option<Option<Volume>>,
}
impl Raw {
    fn collect(now: Instant, volume_due: bool, active: &dyn Fn() -> bool) -> Option<Self> {
        if !active() {
            return None;
        }
        let at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis()
            .try_into()
            .ok()?;
        let current = Cpu::sample();
        let mut mem = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut mem) } != 0
            && mem.ullTotalPhys > 0
            && mem.ullAvailPhys <= mem.ullTotalPhys;
        let mut info = PERFORMANCE_INFORMATION::default();
        let got = unsafe {
            K32GetPerformanceInfo(
                &mut info,
                std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32,
            )
        } != 0;
        if !active() {
            return None;
        }
        let network = Network::sample(now);
        if !active() {
            return None;
        }
        Some(Self {
            at_ms,
            current,
            network,
            volume: volume_due.then(Volume::sample),
            available_bytes: ok.then_some(mem.ullAvailPhys),
            total_bytes: ok.then_some(mem.ullTotalPhys),
            process_count: got.then_some(info.ProcessCount),
        })
    }
}
impl Local {
    fn publish(&mut self, generation: u64, now: Instant, raw: Raw) -> Option<Reading> {
        let performance = self
            .scope
            .performance
            .then(|| {
                self.performance
                    .get_or_insert_with(performance::Sampler::new)
                    .poll()
            })
            .flatten();
        let services = self
            .scope
            .services
            .then(|| self.services.latest(now, generation))
            .flatten();
        // Timestamp the batch after its probes, without extending the
        // freshness of the earliest reading if the system clock changes.
        let at_ms: u64 = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis()
            .try_into()
            .ok()?;
        let wall_age = at_ms.checked_sub(raw.at_ms)?;
        let age = now.elapsed().max(Duration::from_millis(wall_age));
        let ttl_ms = SAMPLE_TTL.checked_sub(age)?.as_millis() as u64;
        if ttl_ms == 0 {
            return None;
        }
        if self
            .cached
            .is_some_and(|(then, _)| now.duration_since(then) > Duration::from_secs(15))
        {
            self.previous = None;
        }
        let cpu_percent = raw.current.zip(self.previous).and_then(|(a, b)| a.since(b));
        self.previous = raw.current;
        let network = raw.network;
        let rates = network
            .as_ref()
            .zip(self.network.as_ref())
            .and_then(|(new, old)| new.since(old));
        self.network = network;
        if let Some(volume) = raw.volume {
            self.volume = Some((now, volume));
        }
        let reading = Reading {
            generation,
            performance,
            services,
            service_status: self.services.status,
            service_sequence: self.services.sequence,
            volume: self.volume.and_then(|(_, v)| v),
            receive_bps: rates.map(|r| r.0),
            send_bps: rates.map(|r| r.1),
            device: "local",
            source: "Win32",
            at_ms,
            ttl_ms,
            cpu_percent,
            available_bytes: raw.available_bytes,
            total_bytes: raw.total_bytes,
            process_count: raw.process_count,
        };
        self.cached = Some((now, reading));
        self.timeline.record(reading, self.archive.as_ref());
        self.history.push_front(reading);
        self.history.truncate(30);
        Some(reading)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn volume_is_not_newer_than_its_batch_and_delays_consume_freshness() {
        let mut local = Local::default();
        let id = local.start_with(Scope::default());
        let start = Instant::now();
        let mut raw = Raw::collect(start, false, &|| true).unwrap();
        raw.volume = Some(Some(Volume {
            at_ms: raw.at_ms,
            total: 100,
            free: 5,
        }));
        raw.at_ms -= 1000;
        let row = local.publish(id, start, raw).unwrap();
        assert!(row.at_ms >= row.volume.unwrap().at_ms);
        assert!(row.ttl_ms > 0 && row.ttl_ms <= 5000);
        let mut late = Raw::collect(start, false, &|| true).unwrap();
        late.at_ms -= 6000;
        assert!(local.publish(id, start, late).is_none());
        assert_eq!(local.history(id).unwrap().len(), 1);
    }

    #[test]
    fn lost_start_reply_cannot_enable_tray_sampling_or_supersede_a_live_grant() {
        let mut local = Local::default();
        let first = local
            .reserve(Scope {
                services: true,
                performance: true,
            })
            .unwrap();
        assert_eq!(local.cancellable(), Some(first));
        assert!(local.active().is_none() && local.subscription().is_none());
        assert!(local.snapshot(first).is_none());
        let next = local.reserve(Scope::default()).unwrap();
        assert!(!local.confirm_read(first));
        local.end(first);
        assert!(local.confirm_read(next));
        assert!(local.reserve(Scope::default()).is_none());
        assert_eq!(local.active(), Some(next));
        assert!(!local.subscription().unwrap().1.services);
        local.stop();
        let expired = local.reserve(Scope::default()).unwrap();
        local.reservation = Some(Instant::now());
        assert!(!local.confirm_read(expired));
        let cancelled = local.reserve(Scope::default()).unwrap();
        local.end(cancelled);
        assert!(!local.confirm_read(cancelled));
        assert!(local.cancellable().is_none());
    }

    #[test]
    fn subscription_shows_only_the_current_scope() {
        let mut local = Local::default();
        assert!(local.subscription().is_none());
        let old = local.start();
        let new = local.start_with(Scope::default());
        local.end(old);
        let (id, scope) = local.subscription().unwrap();
        assert_eq!(id, new);
        assert!(!scope.services && !scope.performance);
        local.end(new);
        assert!(local.subscription().is_none());
    }
    #[test]
    fn basic_scope_never_starts_optional_queries_or_reuses_prior_results() {
        let mut local = Local::default();
        let full = local.start();
        local.read(full).unwrap();
        assert!(local.performance.is_some());
        let basic = local.start_with(Scope::default());
        assert!(local.read(full).is_none());
        let row = local.read(basic).unwrap();
        assert!(row.process_count.is_some());
        assert!(row.performance.is_none() && row.services.is_none());
        assert!(local.performance.is_none());
        assert!(local.refresh_services(row.generation).is_none());
        assert!(!local.services.requested());
        assert!(
            serde_json::from_str::<Scope>(r#"{"services":true,"performance":false,"remote":true}"#)
                .is_err()
        );
    }
    #[test]
    fn missing_cpu_is_unknown() {
        let a = Cpu {
            idle: 10,
            total: 20,
        };
        assert_eq!(a.since(a), None);
        assert_eq!(
            Cpu {
                idle: 20,
                total: 21
            }
            .since(a),
            None
        );
        assert_eq!(
            Cpu {
                idle: 11,
                total: 24
            }
            .since(a),
            Some(75.0)
        );
    }
    #[test]
    fn stalled_counter_does_not_block_revoke_or_repopulate_a_new_grant() {
        let local = Mutex::new(Local::default());
        let old = local.lock().unwrap().start();
        let (entered, waiting) = std::sync::mpsc::channel();
        let (resume, blocked) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let shared = &local;
            let task = scope.spawn(move || {
                Local::collect_shared(shared, old, |now, due, active| {
                    let raw = Raw::collect(now, due, active)?;
                    entered.send(()).unwrap();
                    blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                    assert!(!active());
                    Some(raw)
                })
            });
            waiting.recv_timeout(Duration::from_secs(5)).unwrap();
            let concurrent =
                Local::collect_shared(&local, old, |_, _, _| panic!("duplicate probe"));
            assert!(concurrent.unwrap().is_empty());
            let next = {
                let mut state = local.try_lock().expect("query held the grant lock");
                state.end(old);
                state.start_with(Scope::default())
            };
            assert!(Local::sample_shared(&local, old).is_none());
            let current = Local::sample_shared(&local, next).unwrap();
            assert_eq!(current.len(), 1);
            resume.send(()).unwrap();
            assert!(task.join().unwrap().is_none());
            let state = local.lock().unwrap();
            let rows = state.history(next).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].generation, next);
            assert!(rows[0].services.is_none() && rows[0].performance.is_none());
        });
    }

    #[test]
    fn interrupted_sample_releases_the_slot_for_the_same_grant() {
        let local = Mutex::new(Local::default());
        let id = local.lock().unwrap().start_with(Scope::default());
        assert!(Local::collect_shared(&local, id, |_, _, _| None).is_none());
        assert_eq!(Local::sample_shared(&local, id).unwrap().len(), 1);
    }

    #[test]
    fn history_is_bounded_and_scoped_to_one_grant() {
        let mut local = Local::default();
        let id = local.start();
        for _ in 0..35 {
            local.cached = None;
            local.read(id).unwrap();
        }
        let history = local.snapshot(id).unwrap();
        assert_eq!(history.len(), 30);
        assert!(history.iter().all(|sample| sample.generation == id));
        local.end(id);
        assert_eq!(local.active(), None);
        assert!(local.snapshot(id).is_none());
        let next = local.start();
        assert!(local.snapshot(id).is_none());
        let restarted = local.snapshot(next).unwrap();
        assert_eq!(restarted.len(), 1);
        assert_ne!(id, next);
        assert_eq!(restarted[0].generation, next);
    }
    #[test]
    fn local_counts_and_revoke() {
        let mut s = Local::default();
        assert!(s.read(0).is_none());
        let id = s.start();
        let first = s.read(id).unwrap();
        assert!(first.cpu_percent.is_none());
        assert_eq!(s.read(id).unwrap().at_ms, first.at_ms);
        std::thread::sleep(Duration::from_millis(1100));
        let next = s.read(id).unwrap();
        assert!((0.0..=100.0).contains(&next.cpu_percent.unwrap()));
        assert!(next.process_count.unwrap() > 0);
        assert!(next.total_bytes.unwrap() >= next.available_bytes.unwrap());
        println!(
            "Windows local CPU {:.1}% processes {} physical bytes {}",
            next.cpu_percent.unwrap(),
            next.process_count.unwrap(),
            next.total_bytes.unwrap()
        );
        s.end(id);
        assert!(s.read(id).is_none());
        let new = s.start();
        s.end(id);
        assert!(s.read(id).is_none() && s.read(new).unwrap().cpu_percent.is_none());
    }
}
