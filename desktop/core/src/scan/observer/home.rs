//! Explicit offline samples only. No provider paths, SQL, credentials or automatic discovery.
use super::*;
use crate::explanation::{Assessment, Facts};
const UNITS: [&str; 7] = ["%", "°C", "W", "kWh", "B", "MiB", "ms"];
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
    #[serde(skip)]
    cpu: bool,
}
impl Stats {
    fn evidence(&self, now: u64) -> Option<Facts> {
        let (at, latest) = self.latest?;
        let age_seconds = now.checked_sub(at)?;
        let samples = self.count as u32;
        let median = self.median?;
        let peak = self.peak?.1;
        if self.cpu {
            return (samples >= 3 && age_seconds <= 900).then_some(Facts::Cpu {
                samples,
                latest,
                median,
                peak,
            });
        }
        let unit = UNITS.into_iter().find(|u| *u == self.unit.as_str())?;
        (age_seconds <= 86400).then_some(Facts::Sensor {
            unit,
            samples,
            latest,
            median,
            peak,
            age_seconds,
        })
    }
}
/// Fixed local interpretation. No model calls or transfer of observation grants.
pub fn interpret(rows: &[Stats], group: bool, now: u64) -> Assessment {
    if rows.is_empty()
        || rows.len() > 16
        || (!group && rows.len() != 1)
        || rows
            .iter()
            .any(|r| r.project != rows[0].project || r.device != rows[0].device)
    {
        return Assessment {
            decision: "无法解释此选择。".into(),
            evidence: "未取得同一设备的有效样本集合。".into(),
            limits: "不可跨设备汇总。".into(),
            next: "请重新选择设备。".into(),
        };
    }
    let (decision, evidence) = if group {
        let authorized = rows.len() as u8;
        let mut recent = 0;
        let mut historical = 0;
        for row in rows {
            if let Some(age) = row.latest.and_then(|(at, _)| now.checked_sub(at)) {
                if age <= 900 {
                    recent += 1
                } else if age <= 86400 {
                    historical += 1
                }
            }
        }
        let facts = Facts::Device {
            authorized,
            recent,
            historical,
        };
        match facts {
            Facts::Device {
                recent: 0,
                historical: 0,
                ..
            } => (
                "过去 24 小时没有有效采样。",
                format!("已授权 {authorized} 项，不能据此判断设备离线。"),
            ),
            Facts::Device { recent: 0, .. } => (
                "仅有历史记录，无法判断当前状态。",
                format!(
                    "{historical} 项只有历史记录，{} 项无数据。",
                    authorized - historical
                ),
            ),
            _ => (
                "有近期记录，仍需逐项核对。",
                format!(
                    "15 分钟内有记录 {recent} 项，只有历史记录 {historical} 项，无数据 {} 项。",
                    authorized - recent - historical
                ),
            ),
        }
    } else {
        match rows.first().and_then(|row| row.evidence(now)) {
            Some(Facts::Cpu {
                samples,
                median,
                peak,
                ..
            }) => (
                "请对照 CPU 峰值和中位数。",
                format!("{samples} 条记录，峰值 {peak}%，中位数 {median}%。"),
            ),
            Some(Facts::Sensor {
                samples,
                latest,
                unit,
                age_seconds,
                ..
            }) => (
                if age_seconds > 900 {
                    "仅有历史记录，无法判断当前状态。"
                } else {
                    "请核对传感器用途和告警阈值。"
                },
                format!(
                    "{samples} 条记录，最新值 {latest}{unit}，采样时距快照 {} 分钟。",
                    age_seconds / 60
                ),
            ),
            _ => (
                "样本不足或已过期。",
                "未获得可用于判断的记录，无数据不代表零值。".into(),
            ),
        }
    };
    Assessment {
        decision: decision.into(),
        evidence,
        limits: "仅依据离线样本，无法判断趋势、持续时间或安全性。".into(),
        next: "请先核对采样时间和设备上报设置。".into(),
    }
}
impl Session {
    pub fn open(input: &str, allow_cpu: bool, approve: impl FnOnce(&str) -> bool) -> Result<Self> {
        if input.len() > 512 * 1024 {
            return Err("size".into());
        }
        let mut sample: Sample = serde_json::from_str(input)?;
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
                || !UNITS.contains(&s.unit.as_str())
                || s.cpu && s.unit != "%"
                || s.rows.len() > 3000
                || s.rows
                    .iter()
                    .any(|(_, v)| !v.is_finite() || (s.unit == "%" && !(0.0..=100.0).contains(v)))
            {
                return Err("denied".into());
            }
            if s.cpu && !allow_cpu {
                continue;
            }
            scope.push_str(&format!(
                "\n{} ({}) {}",
                s.id,
                s.unit,
                if s.cpu { "CPU" } else { "" }
            ))
        }
        sample.sensors.retain(|s| allow_cpu || !s.cpu);
        if sample.sensors.is_empty() || !approve(&scope) {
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
            cpu: s.cpu,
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
    fn cpu_disabled_preserves_only_other_grants() -> Result<()> {
        let mut sample: serde_json::Value = serde_json::from_str(DATA)?;
        sample["sensors"].as_array_mut().unwrap().push(
            serde_json::json!({"id":"sensor.temp","unit":"°C","cpu":false,"rows":[[99100,23.5]]}),
        );
        let json = sample.to_string();
        let first = Session::open(&json, false, |summary| {
            summary.contains("sensor.temp") && !summary.contains("pi_cpu")
        })?;
        assert_eq!(first.list().len(), 1);
        let token = first.list()[0].token.clone();
        let group = first.device_token().unwrap();
        assert_eq!(first.device_summary(&group, 100000)?.len(), 1);
        assert!(first.read(&token, 100000)?.sensor == "sensor.temp");
        drop(first);
        let next = Session::open(&json, true, |_| true)?;
        assert_eq!(next.list().len(), 2);
        assert!(next.read(&token, 100000).is_err());
        assert!(next.device_summary(&group, 100000).is_err());
        sample["sensors"][0]["unit"] = serde_json::json!("invalid");
        assert!(Session::open(&sample.to_string(), false, |_| panic!()).is_err());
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
        assert!(interpret(&data, false, 100000).evidence.contains("23.5°C"));
        assert!(
            interpret(&data, true, 100000)
                .evidence
                .contains("15 分钟内有记录 1 项")
        );
        for group in [true, false] {
            assert!(
                interpret(&data, group, 100001)
                    .decision
                    .contains("仅有历史")
            );
        }
        assert!(interpret(&data, true, 200000).decision.contains("没有有效"));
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
        assert!(
            interpret(&[v], false, 100000)
                .evidence
                .contains("中位数 20%")
        );
        assert!(
            interpret(&[a.read(&key, 99000)?], false, 99000)
                .decision
                .contains("样本不足")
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
