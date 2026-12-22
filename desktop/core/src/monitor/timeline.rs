use super::{Local, Reading};
use serde::{Deserialize, Serialize};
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
}
#[derive(Default, Serialize, Clone)]
pub struct Timeline {
    local: VecDeque<Point>,
    hub: VecDeque<Point>,
    state: &'static str,
    latest: Option<Point>,
}
fn append(rows: &mut VecDeque<Point>, p: Point) {
    if rows.back().is_some_and(|last| last.at > p.at) {
        rows.clear()
    }
    if rows.back().is_some_and(|last| p.at - last.at < 15000) {
        return;
    }
    while rows.front().is_some_and(|v| p.at - v.at > 86_400_000) {
        rows.pop_front();
    }
    rows.push_back(p)
}
fn used(total: u64, free: u64) -> Option<f64> {
    (total > 0 && free <= total).then(|| 100.0 * (total - free) as f64 / total as f64)
}
impl Timeline {
    pub(super) fn record(&mut self, r: Reading) {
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
            },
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
            state: t.state,
        })
    }
    pub fn prepare_host(&mut self, broker: super::mqtt::Broker) {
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
            Ok(p) => {
                if t.latest.is_some_and(|last| last.at >= p.at) {
                    return;
                }
                t.latest = Some(p);
                t.state = "ok";
                append(&mut t.hub, p)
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
    fn bounds_gaps_and_revocation() {
        let mut rows = VecDeque::new();
        for i in 0..10000 {
            append(
                &mut rows,
                Point {
                    at: i * 15000,
                    ..Default::default()
                },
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
