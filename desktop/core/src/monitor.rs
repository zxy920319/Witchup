//! Opt-in Windows aggregate counters. Desktop descendants require a separate
//! one-shot request. Observation gives no permission to manage an object.
use serde::Serialize;
mod counters;
mod listeners;
mod performance;
mod services;
pub mod tree;
use counters::{Network, Volume};
use services::Services;
use std::collections::VecDeque;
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
    scope: Scope,
    generation: u64,
    enabled: bool,
    previous: Option<Cpu>,
    cached: Option<(Instant, Reading)>,
    history: VecDeque<Reading>,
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
    pub fn stop(&mut self) {
        self.scope = Scope::default();
        self.enabled = false;
        self.generation = self.generation.wrapping_add(1);
        self.previous = None;
        self.cached = None;
        self.history.clear();
        self.network = None;
        self.services = services::Poll::default();
        self.performance = None;
        self.volume = None;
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
    pub fn read(&mut self, generation: u64) -> Option<Reading> {
        if !self.enabled || generation != self.generation {
            return None;
        }
        let now = Instant::now();
        if let Some((then, reading)) = self.cached {
            let elapsed = now.duration_since(then);
            if elapsed < Duration::from_secs(1) {
                return Some(reading);
            }
            if elapsed > Duration::from_secs(15) {
                self.previous = None
            }
        }
        let current = Cpu::sample();
        let cpu_percent = current.zip(self.previous).and_then(|(a, b)| a.since(b));
        self.previous = current;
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
        let network = Network::sample(now);
        let rates = network
            .as_ref()
            .zip(self.network.as_ref())
            .and_then(|(new, old)| new.since(old));
        self.network = network;
        if self
            .volume
            .is_none_or(|(then, _)| now.duration_since(then) >= Duration::from_secs(30))
        {
            self.volume = Some((now, Volume::sample()));
        }
        let reading = Reading {
            generation,
            performance: if self.scope.performance {
                self.performance
                    .get_or_insert_with(performance::Sampler::new)
                    .poll()
            } else {
                None
            },
            services: if self.scope.services {
                self.services.latest(now, generation)
            } else {
                None
            },
            volume: self.volume.and_then(|(_, v)| v),
            receive_bps: rates.map(|r| r.0),
            send_bps: rates.map(|r| r.1),
            device: "local",
            source: "Win32",
            at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis()
                .try_into()
                .ok()?,
            ttl_ms: 6000,
            cpu_percent,
            available_bytes: ok.then_some(mem.ullAvailPhys),
            total_bytes: ok.then_some(mem.ullTotalPhys),
            process_count: got.then_some(info.ProcessCount),
        };
        self.cached = Some((now, reading));
        self.history.push_front(reading);
        self.history.truncate(30);
        Some(reading)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
