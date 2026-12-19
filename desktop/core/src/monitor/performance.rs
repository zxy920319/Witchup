//! Fixed machine-wide PDH counters. No process counters or user supplied paths.
use super::{Duration, Instant, Serialize, SystemTime, UNIX_EPOCH};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use windows_sys::Win32::System::Performance::*;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Sample {
    at_ms: u64,
    read_bps: Option<f64>,
    write_bps: Option<f64>,
    dedicated_bytes: Option<f64>,
}

// Keep query handles on one thread. Never queue another measurement while
// a slow provider is busy. Dropping this grant disconnects both channels.
pub(super) struct Sampler {
    request: SyncSender<()>,
    response: Receiver<Sample>,
    pending: bool,
    last: Option<Sample>,
}
impl Sampler {
    pub fn new() -> Self {
        let (request, rx) = sync_channel(1);
        let (tx, response) = sync_channel(1);
        let _ = std::thread::Builder::new()
            .name("aggregate-pdh".into())
            .spawn(move || {
                let mut query = None;
                while rx.recv().is_ok() {
                    if query.is_none() {
                        query = Query::open()
                    }
                    let Some(q) = query.as_mut() else { break };
                    let Some(sample) = q.sample() else { break };
                    if tx.send(sample).is_err() {
                        break;
                    }
                }
            });
        Self {
            request,
            response,
            pending: false,
            last: None,
        }
    }
    pub fn poll(&mut self) -> Option<Sample> {
        if let Ok(sample) = self.response.try_recv() {
            self.last = Some(sample);
            self.pending = false;
        }
        if !self.pending {
            self.pending = self.request.try_send(()).is_ok()
        }
        self.last
    }
}
struct Query {
    query: PDH_HQUERY,
    read: PDH_HCOUNTER,
    write: PDH_HCOUNTER,
    gpu: PDH_HCOUNTER,
    prior: Option<Instant>,
}
impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}
fn counter(query: PDH_HQUERY, path: &str) -> PDH_HCOUNTER {
    let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
    let mut handle = null_mut();
    if unsafe { PdhAddEnglishCounterW(query, wide.as_ptr(), 0, &mut handle) } == 0 {
        handle
    } else {
        null_mut()
    }
}
fn valid(value: PDH_FMT_COUNTERVALUE) -> Option<f64> {
    if !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
        return None;
    }
    // Every call explicitly requests PDH_FMT_DOUBLE.
    let number = unsafe { value.Anonymous.doubleValue };
    (number.is_finite() && number >= 0.).then_some(number)
}
fn rate(handle: PDH_HCOUNTER) -> Option<f64> {
    let mut value = PDH_FMT_COUNTERVALUE::default();
    if handle.is_null()
        || unsafe { PdhGetFormattedCounterValue(handle, PDH_FMT_DOUBLE, null_mut(), &mut value) }
            != 0
    {
        return None;
    }
    valid(value)
}
fn dedicated(handle: PDH_HCOUNTER) -> Option<f64> {
    if handle.is_null() {
        return None;
    }
    let (mut bytes, mut count) = (0, 0);
    if unsafe {
        PdhGetFormattedCounterArrayW(handle, PDH_FMT_DOUBLE, &mut bytes, &mut count, null_mut())
    } != PDH_MORE_DATA
        || !(1..=1048576).contains(&bytes)
    {
        return None;
    }
    type Item = PDH_FMT_COUNTERVALUE_ITEM_W;
    // The aligned allocation also accommodates trailing instance strings.
    let mut data = vec![Item::default(); (bytes as usize).div_ceil(size_of::<Item>())];
    if unsafe {
        PdhGetFormattedCounterArrayW(
            handle,
            PDH_FMT_DOUBLE,
            &mut bytes,
            &mut count,
            data.as_mut_ptr(),
        )
    } != 0
        || count == 0
    {
        return None;
    }
    data.get(..count as usize)?
        .iter()
        .map(|item| valid(item.FmtValue))
        .sum()
}
impl Query {
    fn open() -> Option<Self> {
        let mut query = null_mut();
        if unsafe { PdhOpenQueryW(null(), 0, &mut query) } != 0 {
            return None;
        }
        Some(Self {
            query,
            read: counter(query, r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
            write: counter(query, r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
            gpu: counter(query, r"\GPU Adapter Memory(*)\Dedicated Usage"),
            prior: None,
        })
    }
    fn sample(&mut self) -> Option<Sample> {
        let ok = unsafe { PdhCollectQueryData(self.query) } == 0;
        let now = Instant::now();
        let continuous = ok
            && self
                .prior
                .is_some_and(|t| now.duration_since(t) <= Duration::from_secs(15));
        self.prior = ok.then_some(now);
        Some(Sample {
            at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis()
                .try_into()
                .ok()?,
            read_bps: continuous.then(|| rate(self.read)).flatten(),
            write_bps: continuous.then(|| rate(self.write)).flatten(),
            dedicated_bytes: ok.then(|| dedicated(self.gpu)).flatten(),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_sample_has_no_rates() {
        let Some(mut q) = Query::open() else { return };
        let first = q.sample().unwrap();
        assert_eq!((first.read_bps, first.write_bps), (None, None));
        std::thread::sleep(Duration::from_millis(1100));
        let next = q.sample().unwrap();
        println!("PDH {next:?}");
        assert!(next.at_ms > first.at_ms);
    }
    #[test]
    fn invalid_counter_never_becomes_zero() {
        assert_eq!(
            valid(PDH_FMT_COUNTERVALUE {
                CStatus: PDH_MORE_DATA,
                ..Default::default()
            }),
            None
        );
        assert!(rate(null_mut()).is_none() && dedicated(null_mut()).is_none());
    }
}
