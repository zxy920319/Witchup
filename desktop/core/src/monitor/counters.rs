use super::{Duration, Instant, Serialize, SystemTime, UNIX_EPOCH};
use std::collections::BTreeMap;
use windows_sys::Win32::{
    NetworkManagement::{
        IpHelper::{FreeMibTable, GetIfTable2},
        Ndis::IfOperStatusUp,
    },
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::SystemInformation::GetWindowsDirectoryW,
};

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Volume {
    pub at_ms: u64,
    pub total: u64,
    pub free: u64,
}

impl Volume {
    pub fn sample() -> Option<Self> {
        let mut path = [0u16; 261];
        let n = unsafe { GetWindowsDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
        if !(3..path.len()).contains(&n) || path[1..3] != [58, 92] {
            return None;
        }
        path[3] = 0;
        let (mut total, mut free) = (0, 0);
        if unsafe {
            GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
        } == 0
            || free > total
            || total == 0
        {
            return None;
        }
        Some(Self {
            at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis()
                .try_into()
                .ok()?,
            total,
            free,
        })
    }
}

// LUIDs are used only for matching counters in RAM, never serialized.
pub(super) struct Network(Instant, BTreeMap<u64, (u64, u64)>);
impl Network {
    pub fn sample(now: Instant) -> Option<Self> {
        let mut table = std::ptr::null_mut();
        if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
            return None;
        }
        // Windows allocates NumEntries rows in this variable-length table.
        let rows = unsafe {
            std::slice::from_raw_parts(
                std::ptr::addr_of!((*table).Table)
                    .cast::<windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2>(),
                (*table).NumEntries as usize,
            )
        };
        let counters = rows
            .iter()
            .filter(|r| {
                r.OperStatus == IfOperStatusUp && r.InterfaceAndOperStatusFlags._bitfield & 1 != 0
            })
            .map(|r| (unsafe { r.InterfaceLuid.Value }, (r.InOctets, r.OutOctets)))
            .collect::<BTreeMap<_, _>>();
        unsafe { FreeMibTable(table.cast()) };
        (!counters.is_empty()).then_some(Self(now, counters))
    }
    pub fn since(&self, old: &Self) -> Option<(f64, f64)> {
        let dt = self.0.checked_duration_since(old.0)?;
        if dt.is_zero() || dt > Duration::from_secs(15) || self.1.len() != old.1.len() {
            return None;
        }
        let (mut rx, mut tx) = (0u64, 0u64);
        for (id, (a, b)) in &self.1 {
            let (c, d) = old.1.get(id)?;
            rx = rx.checked_add(a.checked_sub(*c)?)?;
            tx = tx.checked_add(b.checked_sub(*d)?)?;
        }
        Some((rx as f64 / dt.as_secs_f64(), tx as f64 / dt.as_secs_f64()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rates_require_continuous_counters() {
        let now = Instant::now();
        let data = |secs, id, n| {
            Network(
                now + Duration::from_secs(secs),
                BTreeMap::from([(id, (n, 24))]),
            )
        };
        let first = data(0, 1, 100);
        assert_eq!(data(2, 1, 150).since(&first), Some((25., 0.)));
        for sample in [
            data(1, 2, 150),
            data(2, 1, 99),
            data(20, 1, 150),
            data(0, 1, 105),
        ] {
            assert!(sample.since(&first).is_none());
        }
    }
    #[test]
    fn windows_counters_are_local() {
        let volume = Volume::sample().unwrap();
        assert!(volume.free <= volume.total);
        let sample = Network::sample(Instant::now());
        println!(
            "System volume total {} free {}, active physical interfaces {}",
            volume.total,
            volume.free,
            sample.map_or(0, |s| s.1.len())
        );
    }
}
