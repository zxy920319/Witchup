//! Smart Home host-integration/gateway.py. Exact read-only, non-retained state only.
use super::timeline::Point;
use crate::{Result, coordinator::local_data, store};
use rumqttc::{
    AsyncClient, ConnectReturnCode, ConnectionError, Event, Incoming, MqttOptions, QoS,
    SubscribeReasonCode, TlsConfiguration, Transport,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::Path, time::Duration};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::oneshot;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Broker {
    pub address: String,
    pub topic: String,
    pub username: String,
    pub password: String,
}
impl Broker {
    fn options(&self) -> Result<MqttOptions> {
        let u = url::Url::parse(&self.address)?;
        let host = u.host_str().ok_or("host")?.trim_matches(['[', ']']);
        let tls = match u.scheme() {
            "mqtts" => true,
            "mqtt" => false,
            _ => return Err("scheme".into()),
        };
        if !u.username().is_empty()
            || u.password().is_some()
            || u.query().is_some()
            || u.fragment().is_some()
            || !matches!(u.path(), "" | "/")
            || u.port() == Some(0)
            || host.is_empty()
            || host.contains('%')
        {
            return Err("address".into());
        }
        if !tls && !private_endpoint(host) {
            return Err("tls".into());
        }
        if self.topic.is_empty()
            || self.topic.len() > 512
            || self.topic.starts_with('$')
            || self.topic.contains(['+', '#'])
            || self.topic.chars().any(char::is_control)
            || !self.topic.ends_with("/state")
        {
            return Err("topic".into());
        }
        if self.username.len() > 512
            || self.password.len() > 4096
            || self.username.contains('\0')
            || self.password.contains('\0')
            || self.username.is_empty() && !self.password.is_empty()
        {
            return Err("credentials".into());
        }
        let mut opts = MqttOptions::new(
            format!("wu-{}", &crate::model_settings::assistant::id()?[..18]),
            host,
            u.port().unwrap_or(if tls { 8883 } else { 1883 }),
        );
        opts.set_keep_alive(Duration::from_secs(20))
            .set_max_packet_size(16384, 8192);
        if tls {
            opts.set_transport(Transport::tls_with_config(TlsConfiguration::Native));
        }
        if !self.username.is_empty() {
            opts.set_credentials(&self.username, &self.password);
        }
        Ok(opts)
    }
}

fn private_endpoint(host: &str) -> bool {
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v)) => {
            v.is_loopback() || v.is_private() || u32::from(v) >> 22 == 0x191
        }
        Ok(std::net::IpAddr::V6(v)) => v.is_loopback() || v.is_unique_local(),
        _ => host == "localhost" || host.ends_with(".ts.net"),
    }
}
pub fn preferences(dir: &Path, action: &str, config: Option<Broker>) -> Result<Option<Broker>> {
    let c = store::control(dir)?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS monitor_broker(id INTEGER PRIMARY KEY CHECK(id=1),sealed BLOB NOT NULL)")?;
    let key = Sha256::digest("wumode-monitor-broker-v1").into();
    match action {
        "save" => {
            let b = config.ok_or("missing")?;
            b.options()?;
            let bytes = local_data(key, &serde_json::to_vec(&b)?, true)?;
            c.execute("INSERT OR REPLACE INTO monitor_broker VALUES(1,?)", [bytes])?;
            Ok(None)
        }
        "forget" => {
            c.execute("DELETE FROM monitor_broker WHERE id=1", [])?;
            Ok(None)
        }
        "read" => {
            let Some(mut b) = saved(&c, key)? else {
                return Ok(None);
            };
            b.password.clear();
            Ok(Some(b))
        }
        _ => Err("action".into()),
    }
}
fn saved(c: &rusqlite::Connection, key: [u8; 32]) -> Result<Option<Broker>> {
    use rusqlite::OptionalExtension;
    let bytes: Option<Vec<u8>> = c
        .query_row("SELECT sealed FROM monitor_broker WHERE id=1", [], |row| {
            row.get(0)
        })
        .optional()?;
    bytes
        .map(|b| Ok(serde_json::from_slice(&local_data(key, &b, false)?)?))
        .transpose()
}
pub fn prepare(dir: &Path, b: Broker, use_saved: bool) -> Result<Broker> {
    let b = if use_saved {
        let old = saved(
            &store::control(dir)?,
            Sha256::digest("wumode-monitor-broker-v1").into(),
        )?
        .ok_or("missing")?;
        if old.address != b.address || old.username != b.username || old.topic != b.topic {
            return Err("changed".into());
        }
        old
    } else {
        b
    };
    b.options()?;
    Ok(b)
}

#[derive(Deserialize)]
struct Sample {
    sample_time: String,
    cpu_percent: Option<f64>,
    memory_percent: Option<f64>,
    disk_percent: Option<f64>,
    uptime: Option<f64>,
    cpu_temperature: Option<f64>,
}
fn parse(bytes: &[u8], now: i64) -> Option<Point> {
    let s: Sample = serde_json::from_slice(bytes).ok()?;
    let at = (OffsetDateTime::parse(&s.sample_time, &Rfc3339)
        .ok()?
        .unix_timestamp_nanos()
        / 1_000_000) as i64;
    if !(-5000..75000).contains(&(now - at)) {
        return None;
    }
    let pct = |v: Option<f64>| v.filter(|n| (0.0..=100.0).contains(n));
    let p = Point {
        at: at.try_into().ok()?,
        cpu: pct(s.cpu_percent),
        memory: pct(s.memory_percent),
        disk: pct(s.disk_percent),
        gpu: None,
        vram: None,
        temperature: s.cpu_temperature.filter(|n| (-40.0..=150.0).contains(n)),
        gap: false,
        uptime: s
            .uptime
            .filter(|h| (0.0..1e6).contains(h))
            .map(|h| (h * 3600.).round() as u64),
    };
    (p.cpu.is_some() || p.memory.is_some() || p.disk.is_some()).then_some(p)
}

pub type Update = std::result::Result<Point, &'static str>;
pub async fn subscribe(b: Broker, mut stop: oneshot::Receiver<()>, update: impl Fn(Update)) {
    tokio::select! {biased;
    _=&mut stop=>{},
    _=listen(b,update)=>{}
    }
}
async fn listen(b: Broker, update: impl Fn(Update)) {
    let mut delay = 2;
    loop {
        let Ok(opts) = b.options() else {
            update(Err("invalid"));
            return;
        };
        let (client, mut events) = AsyncClient::new(opts, 4);
        let mut subscribed = false;
        loop {
            match events.poll().await {
                Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                    if client.subscribe(&b.topic, QoS::AtLeastOnce).await.is_err() {
                        break;
                    }
                }
                Ok(Event::Incoming(Incoming::SubAck(ack))) => {
                    if !matches!(
                        ack.return_codes.as_slice(),
                        [SubscribeReasonCode::Success(_)]
                    ) {
                        update(Err("denied"));
                        return;
                    }
                    subscribed = true;
                    update(Err("waiting"));
                }
                Ok(Event::Incoming(Incoming::Publish(p)))
                    if subscribed && !p.retain && p.topic == b.topic =>
                {
                    let now = (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
                    let sample = parse(&p.payload, now);
                    if sample.is_some() {
                        delay = 2
                    }
                    update(sample.ok_or("invalid"));
                }
                Err(ConnectionError::ConnectionRefused(
                    ConnectReturnCode::NotAuthorized | ConnectReturnCode::BadUserNamePassword,
                )) => {
                    update(Err("denied"));
                    return;
                }
                Err(_) => break,
                _ => {}
            }
        }
        update(Err("offline"));
        tokio::time::sleep(Duration::from_secs(delay)).await;
        delay = (delay * 2).min(60);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> Broker {
        Broker {
            address: "mqtt://127.0.0.1:1883".into(),
            topic: "rp4/hosts/rp4/state".into(),
            username: "reader".into(),
            password: "example".into(),
        }
    }
    #[test]
    fn saved_settings_are_bound_and_redacted() -> Result<()> {
        let d = tempfile::tempdir()?;
        preferences(d.path(), "save", Some(config()))?;
        let mut read = preferences(d.path(), "read", None)?.unwrap();
        assert!(read.password.is_empty());
        read.address = "mqtts://elsewhere.invalid".into();
        assert!(prepare(d.path(), read, true).is_err());
        preferences(d.path(), "forget", None)?;
        assert!(preferences(d.path(), "read", None)?.is_none());
        Ok(())
    }
    #[test]
    fn exact_topics_and_fresh_samples() {
        for t in ["a/+/state", "a/command", "#", "$share/test/a/state"] {
            let mut b = config();
            b.topic = t.into();
            assert!(b.options().is_err())
        }
        let mut b = config();
        b.address = "mqtt://example.org".into();
        assert!(b.options().is_err());
        let raw=br#"{"sample_time":"2026-01-01T00:00:00.000000+00:00","cpu_percent":0,"disk_percent":101,"uptime":1.5}"#;
        let now = 1767225600000;
        let p = parse(raw, now).unwrap();
        assert_eq!(p.cpu, Some(0.));
        assert_eq!(p.disk, None);
        assert_eq!(p.uptime, Some(5400));
        assert!(parse(raw, now + 75000).is_none());
        assert!(parse(raw, now - 6000).is_none());
    }
    #[tokio::test]
    async fn subscribes_only_to_state_and_disconnects() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut b = config();
        b.address = format!("mqtt://{}", listener.local_addr().unwrap());
        let broker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let packet = |s: &mut std::net::TcpStream, kind| {
                let mut head = [0; 2];
                s.read_exact(&mut head).unwrap();
                assert_eq!(head[0], kind);
                let mut data = vec![0; head[1] as usize];
                s.read_exact(&mut data).unwrap();
                data
            };
            packet(&mut stream, 0x10);
            stream.write_all(&[0x20, 2, 0, 0]).unwrap();
            let sub = packet(&mut stream, 0x82);
            assert_eq!(&sub[4..sub.len() - 1], b"rp4/hosts/rp4/state");
            stream.write_all(&[0x90, 3, sub[0], sub[1], 1]).unwrap();
            let t = OffsetDateTime::now_utc().unix_timestamp();
            let ts = OffsetDateTime::from_unix_timestamp(t).unwrap().to_string();
            let iso = format!("{}T{}Z", &ts[..10], &ts[11..19]);
            for kind in [0x31, 0x30] {
                let mut data = b"\x00\x13rp4/hosts/rp4/state".to_vec();
                let val = if kind == 0x31 { 95 } else { 16 };
                data.extend(format!(r#"{{"sample_time":"{iso}","cpu_percent":{val}}}"#).bytes());
                stream.write_all(&[kind, data.len() as u8]).unwrap();
                stream.write_all(&data).unwrap();
            }
            let mut one = [0];
            assert_eq!(stream.read(&mut one).unwrap(), 0);
        });
        let (send, stop) = oneshot::channel();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let client = tokio::spawn(subscribe(b, stop, move |v| {
            let _ = tx.send(v);
        }));
        let point = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(p) = rx.recv().await.unwrap() {
                    return p;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(point.cpu, Some(16.));
        drop(send);
        client.await.unwrap();
        broker.join().unwrap();
    }
}
