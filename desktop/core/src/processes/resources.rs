use super::*;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Performance::*;
mod icon;
#[derive(Default, Serialize, Clone)]
pub(super) struct Metrics {
    cpu: Option<f64>,
    gpu: Option<f64>,
    vram: Option<u64>,
    icon: Option<String>,
    task: Option<String>,
}
fn ticks(h: HANDLE) -> Option<u64> {
    let mut t = [FILETIME::default(); 4];
    if unsafe { GetProcessTimes(h, &mut t[0], &mut t[1], &mut t[2], &mut t[3]) } == 0 {
        return None;
    }
    Some(
        t[2..]
            .iter()
            .map(|t| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime))
            .sum(),
    )
}
struct Query(PDH_HQUERY);
impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.0);
        }
    }
}
fn counter(q: &Query, name: *const u16) -> PDH_HCOUNTER {
    let mut c = null_mut();
    if unsafe { PdhAddEnglishCounterW(q.0, name, 0, &mut c) } == 0 {
        c
    } else {
        null_mut()
    }
}
fn collect(c: PDH_HCOUNTER, sum: bool) -> BTreeMap<u32, f64> {
    let mut out = BTreeMap::<u32, f64>::new();
    if c.is_null() {
        return out;
    }
    let (mut bytes, mut count) = (0, 0);
    unsafe {
        if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut bytes, &mut count, null_mut())
            != PDH_MORE_DATA
            || bytes > 32 * 1024 * 1024
        {
            return out;
        }
        let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
        let ptr = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut bytes, &mut count, ptr) != 0 {
            return out;
        }
        for i in 0..count as usize {
            let item = ptr.add(i).read_unaligned();
            if item.FmtValue.CStatus > 1 || item.szName.is_null() {
                continue;
            }
            let mut name = String::new();
            for n in 0..24 {
                let x = *item.szName.add(n);
                if x == 0 {
                    break;
                }
                name.push(x as u8 as char)
            }
            let Some(pid) = name
                .strip_prefix("pid_")
                .and_then(|s| s.split_once('_'))
                .and_then(|(id, _)| id.parse().ok())
            else {
                continue;
            };
            let v = item.FmtValue.Anonymous.doubleValue;
            if v.is_finite() && v >= 0.0 {
                let a = out.entry(pid).or_default();
                *a = if sum { *a + v } else { a.max(v.min(100.0)) }
            }
        }
    }
    out
}
fn tasks(dir: &Path) -> BTreeMap<(u32, String), String> {
    let Ok(db) = control(dir) else {
        return Default::default();
    };
    let Ok(mut stmt)=db.prepare("SELECT pid,birth,substr(hex(execution),1,12) FROM turns WHERE pid IS NOT NULL AND birth IS NOT NULL AND phase IN ('started','result')") else{return Default::default()};
    stmt.query_map([], |r| {
        Ok(((r.get(0)?, r.get::<_, u64>(1)?.to_string()), r.get(2)?))
    })
    .into_iter()
    .flatten()
    .flatten()
    .collect()
}
pub(super) fn populate(dir: &Path, rows: &mut [Row], live: impl Fn() -> bool) -> Result<()> {
    let task = tasks(dir);
    let mut q = null_mut();
    let query = (unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) } == 0).then(|| Query(q));
    let (engine, mem) = query
        .as_ref()
        .map(|q| {
            (
                counter(q, windows_sys::w!(r"\GPU Engine(*)\Utilization Percentage")),
                counter(
                    q,
                    windows_sys::w!(r"\GPU Process Memory(*)\Dedicated Usage"),
                ),
            )
        })
        .unwrap_or_default();
    let starts: Vec<_> = rows
        .iter()
        .map(|r| {
            let h = handle(r.pid, false)?;
            if birth(h.0)?.to_string() != r.birth {
                return None;
            }
            let t = ticks(h.0)?;
            Some((h, t, Instant::now()))
        })
        .collect();
    if let Some(q) = &query {
        unsafe {
            PdhCollectQueryData(q.0);
        }
    }
    std::thread::sleep(Duration::from_millis(350));
    if let Some(q) = &query {
        unsafe {
            PdhCollectQueryData(q.0);
        }
    }
    let gpu = collect(engine, false);
    let vram = collect(mem, true);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let mut icons = BTreeMap::new();
    for (r, first) in rows.iter_mut().zip(starts) {
        if !live() {
            return Err("cancelled".into());
        }
        let Some((h, t, start)) = first else { continue };
        if handle(r.pid, false)
            .and_then(|p| birth(p.0))
            .map(|b| b.to_string())
            .as_ref()
            != Some(&r.birth)
        {
            continue;
        }
        r.resources.cpu = ticks(h.0)
            .and_then(|end| end.checked_sub(t))
            .map(|dt| (dt as f64 / 100000.0 / start.elapsed().as_secs_f64() / cores).min(100.0));
        r.resources.gpu = gpu.get(&r.pid).copied();
        r.resources.vram = vram.get(&r.pid).map(|v| *v as u64);
        r.resources.task = task.get(&(r.pid, r.birth.clone())).cloned();
        if let Some(path) = &r.path {
            r.resources.icon = icons
                .entry(path.clone())
                .or_insert_with(|| icon::load(path))
                .clone();
        }
    }
    Ok(())
}
