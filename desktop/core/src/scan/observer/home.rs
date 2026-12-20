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
    pub fn device_token(&self) -> Option<String> {
        use sha2::{Digest, Sha256};
        // Bind a whole-device choice to this exact set of ephemeral grants.
        if self.tokens.is_empty() || Instant::now() >= self.expires {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(b"home.device/v1");
        for token in &self.tokens {
            hash.update(token.as_bytes())
        }
        Some(format!("{:x}", hash.finalize()))
    }
    pub fn device_summary(&self, token: &str, now: u64) -> Result<Vec<Stats>> {
        if self.device_token().as_deref() != Some(token) {
            return Err("unknown".into());
        }
        let stats = self
            .tokens
            .iter()
            .map(|t| self.read(t, now))
            .collect::<Result<Vec<_>>>()?;
        if Instant::now() >= self.expires {
            return Err("expired".into());
        }
        Ok(stats)
    }
    pub fn revoke(&mut self, token: &str) -> Result<()> {
        if Instant::now() >= self.expires {
            return Err("expired".into());
        }
        let idx = self
            .tokens
            .iter()
            .position(|t| t == token)
            .ok_or("unknown")?;
        self.tokens.remove(idx);
        self.sample.sensors.remove(idx);
        Ok(())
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
    fn revoke_only_selected_sensor_without_renewal() -> Result<()> {
        let mut sample: serde_json::Value = serde_json::from_str(DATA)?;
        sample["sensors"].as_array_mut().unwrap().push(
            serde_json::json!({"id":"sensor.temp","unit":"°C","cpu":false,"rows":[[99100,23.5]]}),
        );
        let json = sample.to_string();
        let mut a = Session::open(&json, true, |scope| {
            scope.contains("sensor.temp") && scope.contains("sensor.pi_cpu")
        })?;
        let deadline = a.expires;
        let list = a.list();
        assert_eq!(list.len(), 2);
        let first = &list[0].token;
        let other = &list[1].token;
        assert!(a.revoke("sensor.temp").is_err());
        assert_eq!(a.read(first, 100000)?.count, 3);
        let group = a.device_token().unwrap();
        assert_eq!(a.device_summary(&group, 100000)?.len(), 2);
        assert!(a.device_summary(other, 100000).is_err());
        assert!(a.read(&group, 100000).is_err());
        a.revoke(first)?;
        assert!(a.device_summary(&group, 100000).is_err());
        let next = a.device_token().unwrap();
        let data = a.device_summary(&next, 100000)?;
        assert_eq!(data.len(), 1);
        assert_eq!(data[0].sensor, "sensor.temp");
        assert!(a.read(first, 100000).is_err() && a.revoke(first).is_err());
        assert_eq!(a.list()[0].token, *other);
        assert_eq!(a.read(other, 100000)?.latest, Some((99100, 23.5)));
        assert_eq!(a.expires, deadline);
        a.revoke(other)?;
        assert!(a.device_token().is_none() && a.device_summary(&next, 100000).is_err());
        assert!(a.list().is_empty() && a.read(other, 100000).is_err());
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
