use super::{Local, Reading, archive};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
#[derive(Clone, Copy, Serialize, Deserialize, Default)]
pub struct Point {
    #[serde(default)]
    pub at: u64,
    pub cpu: Option<f64>,
    pub memory: Option<f64>,
    pub disk: Option<f64>,
    pub gpu: Option<f64>,
    pub uptime: Option<u64>,
    pub vram: Option<f64>,
    pub temperature: Option<f64>,
    pub gap: bool,
}
#[derive(Default, Serialize, Clone)]
pub struct Timeline {
    host_epoch: u64,
    local: VecDeque<Point>,
    hub: VecDeque<Point>,
    state: &'static str,
    latest: Option<Point>,
    pub save_error: bool,
    #[serde(skip)]
    archive: Option<archive::Archive>,
    #[serde(skip)]
    source: Option<archive::Source>,
}
fn append(
    rows: &mut VecDeque<Point>,
    mut p: Point,
    sink: Option<(&archive::Archive, archive::Source)>,
) {
    if rows.back().is_some_and(|last| last.at > p.at) {
        rows.clear()
    }
    // Keep the first usable measurements after warm-up, even during short runs.
    if rows.back().is_some_and(|last| {
        let warmed = (last.cpu.is_none() && p.cpu.is_some())
            || (last.vram.is_none() && p.vram.is_some())
            || (last.gpu.is_none() && p.gpu.is_some());
        last.at == p.at || (p.at - last.at < 15000 && !warmed && !p.gap)
    }) {
        return;
    }
    while rows.front().is_some_and(|v| p.at - v.at > 86_400_000) {
        rows.pop_front();
    }
    p.gap |= rows.is_empty();
    if let Some((a, key)) = sink {
        a.record(key, p);
    }
    rows.push_back(p)
}
fn used(total: u64, free: u64) -> Option<f64> {
    (total > 0 && free <= total).then(|| 100.0 * (total - free) as f64 / total as f64)
}
impl Timeline {
    pub fn with_saved(mut self, local: bool, hub: bool) -> Self {
        if let Some(a) = self.archive.take() {
            let mut merge = |rows: &mut VecDeque<Point>, source| {
                if let Some(mut past) = a.load(source) {
                    if let Some(first) = rows.front() {
                        past.retain(|p| p.at < first.at);
                    }
                    past.append(rows);
                    *rows = past;
                } else {
                    self.save_error = true;
                }
            };
            if local {
                merge(&mut self.local, archive::LOCAL)
            }
            if hub && let Some(src) = self.source {
                merge(&mut self.hub, src)
            }
            self.save_error |= a.failed();
        }
        self
    }
    pub(super) fn record(&mut self, r: Reading, store: Option<&archive::Archive>) {
        let at = r.at_ms;
        append(
            &mut self.local,
            Point {
                at,
                cpu: r.cpu_percent,
                memory: r
                    .total_bytes
                    .zip(r.available_bytes)
                    .and_then(|(t, f)| used(t, f)),
                disk: r
                    .volume
                    .filter(|v| matches!(at.checked_sub(v.at_ms), Some(0..60000)))
                    .and_then(|v| used(v.total, v.free)),
                gpu: r
                    .performance
                    .filter(|v| matches!(at.checked_sub(v.at_ms), Some(0..15000)))
                    .and_then(|v| v.busiest_gpu_percent),
                uptime: None,
                vram: r
                    .performance
                    .filter(|v| matches!(at.checked_sub(v.at_ms), Some(0..15000)))
                    .and_then(|v| v.dedicated_bytes)
                    .map(|n| n / 1073741824.0),
                ..Default::default()
            },
            store.map(|a| (a, archive::LOCAL)),
        )
    }
}
impl Local {
    pub fn timeline(&self, g: u64, local_after: u64, hub_after: u64) -> Option<Timeline> {
        fn since(rows: &VecDeque<Point>, after: u64) -> VecDeque<Point> {
            let start = rows.partition_point(|p| p.at <= after);
            rows.range(start..).copied().collect()
        }
        let t = &self.timeline;
        (self.active() == Some(g)).then(|| Timeline {
            host_epoch: t.host_epoch,
            local: since(&t.local, local_after),
            hub: since(&t.hub, hub_after),
            latest: t.latest,
            archive: self.archive.clone(),
            save_error: false,
            source: if t.latest.is_some() {
                self.host_source
            } else {
                None
            },
            state: t.state,
        })
    }
    pub fn paused_history(&self) -> Option<Timeline> {
        self.cancellable().is_none().then(|| Timeline {
            archive: self.archive.clone(),
            ..Default::default()
        })
    }
    // A binding gets a subscription check even with monitoring off. The check
    // ends on SUBACK. Only an active local generation can retain telemetry.
    pub fn sync_host(
        &mut self,
        lease: Option<(String, super::mqtt::Broker)>,
    ) -> Option<(u64, super::mqtt::Broker, tokio::sync::oneshot::Receiver<()>)> {
        if self.host_lease != lease {
            // A refreshed password does not change the source or its history.
            let rotation = matches!((&self.host_lease,&lease),(Some((d,a)),Some((e,b))) if d==e && a.address==b.address && a.username==b.username && a.topic==b.topic);
            self.host_epoch += 1;
            self.stop_host = None;
            self.host_lease = lease;
            self.host_session = None;
            if !rotation {
                self.timeline.host_epoch = self.host_epoch;
                self.host_checked = false;
                self.host_source = None;
                self.timeline.hub.clear();
                self.timeline.latest = None;
                self.timeline.state = "unavailable";
            }
        }
        let (device, broker) = self.host_lease.as_ref()?;
        let active = self.active();
        if self.host_session == active
            && (self.stop_host.is_some() || active.is_none() && self.host_checked)
        {
            return None;
        }
        self.host_epoch += 1;
        self.host_session = active;
        let mut key = Sha256::new();
        for field in [device, &broker.address, &broker.username, &broker.topic] {
            key.update(field.as_bytes());
            key.update([0]);
        }
        self.host_source = Some(key.finalize().into());
        if self.timeline.latest.is_none() {
            self.timeline.state = "checking";
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.stop_host = Some(tx);
        Some((self.host_epoch, broker.clone(), rx))
    }
    pub fn monitor_check(&self) -> &'static str {
        if self.host_checked {
            "ready"
        } else {
            self.timeline.state
        }
    }
    pub fn host_event(&mut self, epoch: u64, result: super::mqtt::Update) {
        if self.host_epoch != epoch || self.stop_host.is_none() {
            return;
        }
        if matches!(result, Err("waiting") | Ok(_)) {
            self.host_checked = true;
        }
        if matches!(result, Err("denied" | "offline" | "invalid")) {
            self.host_checked = false;
        }
        if let Some(g) = self.host_session {
            if matches!(result, Err("waiting")) && self.timeline.state == "ok" {
                return;
            }
            self.update_host(g, result)
        } else if let Err(state) = result {
            self.timeline.state = state;
            if self.host_checked {
                self.stop_host = None;
            }
        }
    }
    pub fn update_host(&mut self, g: u64, result: super::mqtt::Update) {
        if self.active() != Some(g) {
            return;
        }
        let t = &mut self.timeline;
        match result {
            Ok(mut p) => {
                if t.latest.is_some_and(|last| last.at >= p.at) {
                    return;
                }
                p.gap = t.state != "ok";
                t.latest = Some(p);
                t.state = "ok";
                append(&mut t.hub, p, self.archive.as_ref().zip(self.host_source))
            }
            Err(state) => {
                t.state = state;
                if state == "denied" {
                    t.latest = None;
                    t.hub.clear()
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_runs_preserve_first_usable_gpu_sample() {
        let mut rows = VecDeque::new();
        append(
            &mut rows,
            Point {
                at: 1000,
                ..Default::default()
            },
            None,
        );
        append(
            &mut rows,
            Point {
                at: 5000,
                gpu: Some(0.),
                vram: Some(3.2),
                ..Default::default()
            },
            None,
        );
        assert!(rows[0].gap);
        assert!(!rows[1].gap);
        assert_eq!(rows[1].gpu, Some(0.));
    }
    #[test]
    fn binding_checks_subscription_without_collecting_and_retires_old_sessions() {
        let mut l = Local::default();
        let lease = Some((
            "device".to_owned(),
            super::super::mqtt::Broker {
                address: "mqtts://hub.example".into(),
                topic: "host/main/state".into(),
                username: "reader".into(),
                password: "example".into(),
            },
        ));
        let (probe, _, mut stop) = l.sync_host(lease.clone()).unwrap();
        l.host_event(probe, Err("waiting"));
        assert_eq!(l.monitor_check(), "ready");
        assert!(matches!(
            stop.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
        assert!(l.sync_host(lease.clone()).is_none());
        let g = l.start();
        let (active, _, _rx) = l.sync_host(lease.clone()).unwrap();
        l.host_event(probe, Ok(Point::default()));
        assert!(l.timeline(g, 0, 0).unwrap().hub.is_empty());
        l.host_event(active, Ok(Point { at: 5, ..Point::default() }));
        assert!(l.timeline(g, 0, 0).unwrap().latest.is_some());
        let mut rotated = lease.clone();
        rotated.as_mut().unwrap().1.password = "new".into();
        assert!(l.sync_host(rotated).is_some());
        assert_eq!(l.timeline(g, 0, 0).unwrap().hub.len(), 1);
        l.sync_host(None);
        l.host_event(active, Ok(Point::default()));
        assert!(l.timeline(g, 0, 0).unwrap().latest.is_none());
        assert!(l.sync_host(lease).is_some());
        assert_eq!(l.active(), Some(g));
    }
    #[test]
    fn bounds_gaps_and_revocation() {
        let mut rows = VecDeque::new();
        for i in 0..10000 {
            append(
                &mut rows,
                Point {
                    at: i * 15000,
                    ..Default::default()
                },
                None,
            )
        }
        assert_eq!(rows.len(), 5761);
        let mut l = Local::default();
        let g = l.start();
        l.update_host(
            g,
            Ok(Point {
                at: 5,
                ..Point::default()
            }),
        );
        l.update_host(g, Ok(Point::default()));
        assert_eq!(l.timeline(g, 0, 0).unwrap().latest.unwrap().at, 5);
        l.update_host(g, Err("offline"));
        assert_eq!(l.timeline(g, 0, 0).unwrap().hub.len(), 1);
        l.update_host(g, Err("denied"));
        assert!(l.timeline(g, 0, 0).unwrap().hub.is_empty());
        l.stop();
        let next = l.start();
        l.update_host(g, Ok(Point::default()));
        assert!(l.timeline(g, 0, 0).is_none());
        assert!(l.timeline(next, 0, 0).unwrap().hub.is_empty());
    }
}
