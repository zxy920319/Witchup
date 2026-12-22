//! Fixed PDH counters. Only machine-wide aggregates leave the sampling thread.
use super::{Duration, Instant, Serialize, SystemTime, UNIX_EPOCH};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use windows_sys::Win32::System::Performance::*;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Sample {
    pub(super) at_ms: u64,
    read_bps: Option<f64>,
    write_bps: Option<f64>,
    pub(super) dedicated_bytes: Option<f64>,
    dedicated_total: Option<u64>,
    pub(super) busiest_gpu_percent: Option<f64>,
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
    engines: PDH_HCOUNTER,
    dedicated_total: Option<u64>,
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
type Item = PDH_FMT_COUNTERVALUE_ITEM_W;
fn array(
    handle: PDH_HCOUNTER,
    summarize: impl FnOnce(&[Item], usize, usize) -> Option<f64>,
) -> Option<f64> {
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
    let rows = data.get(..count as usize)?;
    let start = data.as_ptr() as usize + size_of_val(rows);
    let end = data.as_ptr() as usize + (bytes as usize).min(size_of_val(data.as_slice()));
    summarize(rows, start, end)
}
fn dedicated(handle: PDH_HCOUNTER) -> Option<f64> {
    array(handle, |rows, _, _| {
        rows.iter().map(|item| valid(item.FmtValue)).sum()
    })
}
// One engine has contributions from many processes. Do not retain PID prefixes
// or sum unrelated physical engines as if they were one percentage.
fn engine_key(name: &str) -> Option<&str> {
    let (_, suffix) = name.split_once("_luid_")?;
    let (key, _) = suffix.split_once("_engtype_")?;
    let (adapter, indices) = key.split_once("_phys_")?;
    if adapter.is_empty() {
        return None;
    }
    let (physical, engine) = indices.split_once("_eng_")?;
    physical.parse::<u32>().ok()?;
    engine.parse::<u32>().ok()?;
    Some(key)
}
#[derive(Default)]
struct Engines(std::collections::BTreeMap<String, f64>);
impl Engines {
    fn add(&mut self, name: &str, percent: f64) -> Option<()> {
        let key = engine_key(name)?;
        if let Some(total) = self.0.get_mut(key) {
            *total += percent;
        } else {
            self.0.insert(key.to_owned(), percent);
        }
        Some(())
    }
    fn busiest(self) -> Option<f64> {
        self.0.into_values().reduce(f64::max).map(|p| p.min(100.0))
    }
}
fn busiest(handle: PDH_HCOUNTER) -> Option<f64> {
    array(handle, |rows, start, end| {
        let mut totals = Engines::default();
        for item in rows {
            let ptr = item.szName;
            if (ptr as usize) < start || !ptr.is_aligned() {
                return None;
            }
            let n = (end.checked_sub(ptr as usize)? / 2).min(256);
            if n == 0 {
                return None;
            }
            // PDH embeds each null-terminated name in the returned allocation.
            // Read only within the trailing bytes and stop at the first NUL.
            let mut name = [0u8; 256];
            let mut length = 0;
            for (i, byte) in name.iter_mut().take(n).enumerate() {
                let unit = unsafe { ptr.add(i).read() };
                if unit == 0 {
                    break;
                }
                if i + 1 == n || unit > 127 {
                    return None;
                }
                *byte = unit as u8;
                length += 1;
            }
            totals.add(
                std::str::from_utf8(&name[..length]).ok()?,
                valid(item.FmtValue)?,
            )?;
        }
        totals.busiest()
    })
}
// Use the total across hardware adapters to match the aggregate PDH counter.
fn dedicated_total() -> Option<u64> {
    use windows::Win32::Graphics::Dxgi::*;
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut total = 0u64;
    for i in 0..32 {
        let adapter = match unsafe { factory.EnumAdapters1(i) } {
            Ok(a) => a,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => return (total > 0).then_some(total),
            Err(_) => return None,
        };
        let info = unsafe { adapter.GetDesc1() }.ok()?;
        if info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
            total = total.checked_add(info.DedicatedVideoMemory as u64)?;
        }
    }
    None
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
            engines: counter(query, r"\GPU Engine(*)\Utilization Percentage"),
            dedicated_total: dedicated_total(),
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
            dedicated_total: self.dedicated_total,
            dedicated_bytes: ok.then(|| dedicated(self.gpu)).flatten(),
            busiest_gpu_percent: continuous.then(|| busiest(self.engines)).flatten(),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn busiest_combines_processes_but_not_devices_or_engines() {
        let mut e = Engines::default();
        assert_eq!(Engines::default().busiest(), None);
        assert_eq!(busiest(null_mut()), None);
        assert!(e.add("invalid", 55.).is_none());
        e.add("pid_1_luid_a_phys_0_eng_0_engtype_3D", 32.).unwrap();
        e.add("pid_2_luid_a_phys_0_eng_0_engtype_3D", 41.).unwrap();
        e.add("pid_2_luid_b_phys_0_eng_0_engtype_3D", 62.).unwrap();
        e.add("pid_1_luid_a_phys_1_eng_0_engtype_3D", 20.).unwrap();
        e.add("pid_1_luid_a_phys_0_eng_2_engtype_Copy", 14.)
            .unwrap();
        assert_eq!(e.busiest(), Some(73.));
    }
    #[test]
    fn first_sample_has_no_rates() {
        let Some(mut q) = Query::open() else { return };
        let first = q.sample().unwrap();
        assert!(first.busiest_gpu_percent.is_none());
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
