//! Explicit offline samples only. No provider paths, SQL, credentials or automatic discovery.
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    project: String,
    device: String,
    sensors: Vec<Sensor>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sensor {
    id: String,
    unit: String,
    cpu: bool,
    rows: Vec<(u64, f64)>,
}
pub struct Session {
    sample: Sample,
    tokens: Vec<String>,
    expires: Instant,
}
#[derive(Serialize, Debug)]
pub struct Stats {
    project: String,
    device: String,
    sensor: String,
    unit: String,
    count: usize,
    latest: Option<(u64, f64)>,
    peak: Option<(u64, f64)>,
    median: Option<f64>,
    recent: bool,
    spike: Option<bool>,
}
impl Session {
    pub fn open(input: &str, allow_cpu: bool, approve: impl FnOnce(&str) -> bool) -> Result<Self> {
        if input.len() > 512 * 1024 {
            return Err("size".into());
        }
        let sample: Sample = serde_json::from_str(input)?;
        let valid = |id: &str| {
            !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        };
        if !valid(&sample.project)
            || !valid(&sample.device)
            || !(1..=16).contains(&sample.sensors.len())
        {
            return Err("scope".into());
        }
        let mut scope = format!("{} / {}", sample.project, sample.device);
        let mut seen = std::collections::HashSet::new();
        for s in &sample.sensors {
            let suffix = s.id.strip_prefix("sensor.").ok_or("sensor")?;
            if !valid(suffix)
                || suffix.bytes().any(|b| b.is_ascii_uppercase() || b == b'-')
                || !seen.insert(&s.id)
                || !matches!(
                    s.unit.as_str(),
                    "%" | "°C" | "W" | "kWh" | "B" | "MiB" | "ms"
                )
                || s.cpu && (!allow_cpu || s.unit != "%")
                || s.rows.len() > 3000
                || s.rows
                    .iter()
                    .any(|(_, v)| !v.is_finite() || (s.unit == "%" && !(0.0..=100.0).contains(v)))
            {
                return Err("denied".into());
            }
            scope.push_str(&format!(
                "\n{} ({}) {}",
                s.id,
                s.unit,
                if s.cpu { "CPU" } else { "" }
            ))
        }
        if !approve(&scope) {
            return Err("denied".into());
        }
        let mut tokens = Vec::new();
        for _ in &sample.sensors {
            let mut buf = [0u8; 32];
            if unsafe {
                windows_sys::Win32::Security::Cryptography::BCryptGenRandom(
                    std::ptr::null_mut(),
                    buf.as_mut_ptr(),
                    32,
                    windows_sys::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            } != 0
            {
                return Err("rng".into());
            }
            tokens.push(buf.iter().map(|b| format!("{b:02x}")).collect())
        }
        Ok(Self {
            sample,
            tokens,
            expires: Instant::now() + Duration::from_secs(120),
        })
    }
    pub fn list(&self) -> Vec<Choice> {
        if Instant::now() >= self.expires {
            return vec![];
        }
        self.tokens
            .iter()
            .zip(&self.sample.sensors)
            .map(|(t, s)| Choice {
                token: t.clone(),
                name: format!("{} · {}", self.sample.device, s.id),
            })
            .collect()
    }
    pub fn read(&self, token: &str, now: u64) -> Result<Stats> {
        let idx = self
            .tokens
            .iter()
            .position(|t| t == token)
            .ok_or("unknown")?;
        if Instant::now() >= self.expires {
            return Err("expired".into());
        }
        let s = &self.sample.sensors[idx];
        let mut rows: Vec<_> = s
            .rows
            .iter()
            .copied()
            .filter(|(at, _)| *at <= now && now - *at <= 86400)
            .collect();
        rows.sort_unstable_by_key(|r| r.0);
        if rows.windows(2).any(|p| p[0].0 == p[1].0) {
            return Err("duplicate time".into());
        }
        let latest = rows.last().copied();
        let peak = rows.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1));
        rows.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        let n = rows.len();
        let median = (n > 0).then(|| rows[(n - 1) / 2].1.midpoint(rows[n / 2].1));
        let recent = n >= 3 && latest.is_some_and(|(at, _)| now - at <= 900);
        let spike = peak
            .zip(median)
            .filter(|_| recent && s.cpu)
            .map(|((_, v), m)| v - m >= 30.);
        Ok(Stats {
            project: self.sample.project.clone(),
            device: self.sample.device.clone(),
            sensor: s.id.clone(),
            unit: s.unit.clone(),
            count: n,
            latest,
            peak,
            median,
            recent,
            spike,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const DATA: &str = r#"{"project":"test","device":"pi","sensors":[{"id":"sensor.pi_cpu","unit":"%","cpu":true,"rows":[[99100,50],[99000,20],[98000,10],[100001,99],[1,99]]}]}"#;
    #[test]
    fn permissions() -> Result<()> {
        for input in [
            "",
            DATA,
            &DATA.replace("sensor.", "switch."),
            &DATA.replace("true", "false").replace("50]", "150]"),
        ] {
            assert!(Session::open(input, false, |_| panic!()).is_err())
        }
        assert!(Session::open(DATA, true, |_| false).is_err());
        let mut a = Session::open(DATA, true, |_| true)?;
        let key = a.list()[0].token.clone();
        assert!(a.read("sensor.pi_cpu", 100000).is_err());
        let b = Session::open(DATA, true, |_| true)?;
        assert!(b.read(&key, 100000).is_err());
        a.expires = Instant::now();
        assert!(a.list().is_empty() && a.read(&key, 100000).is_err());
        Ok(())
    }
    #[test]
    fn freshness() -> Result<()> {
        let a = Session::open(DATA, true, |_| true)?;
        let key = a.list()[0].token.clone();
        let v = a.read(&key, 100000)?;
        assert_eq!(
            (v.count, v.latest, v.median, v.peak, v.spike),
            (
                3,
                Some((99100, 50.)),
                Some(20.),
                Some((99100, 50.)),
                Some(true)
            )
        );
        assert!(!a.read(&key, 99000)?.recent);
        assert!(!a.read(&key, 200000)?.recent);
        assert_eq!(a.read(&key, 200000)?.count, 0);
        let b = Session::open(&DATA.replace("100001", "100002"), true, |_| true)?;
        assert_eq!(b.read(&b.list()[0].token, 100001)?.spike, None);
        let c = Session::open(
            &DATA.replace("true", "false").replace("pi_cpu", "pi_load"),
            false,
            |_| true,
        )?;
        assert_eq!(c.read(&c.list()[0].token, 100000)?.spike, None);
        Ok(())
    }
}
