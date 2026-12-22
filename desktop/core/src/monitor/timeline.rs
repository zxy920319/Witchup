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
    pub fn prepare_host(&mut self, broker: super::mqtt::Broker) {
        let mut key = Sha256::new();
        for field in [&broker.address, &broker.username, &broker.topic] {
            key.update(field.as_bytes());
            key.update([0]);
        }
        self.host_source = Some(key.finalize().into());
        self.broker = Some(broker);
        self.timeline.state = "checking";
    }
    pub fn start_host(
        &mut self,
        g: u64,
    ) -> Option<(super::mqtt::Broker, tokio::sync::oneshot::Receiver<()>)> {
        if self.active() != Some(g) {
            return None;
        }
        let b = self.broker.take()?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.stop_host = Some(tx);
        Some((b, rx))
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
