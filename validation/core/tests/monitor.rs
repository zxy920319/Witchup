use desktop_probe::{Gate, control};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

#[derive(Debug, PartialEq)]
enum Status {
    Unknown,
    Offline,
    Stale,
    Current,
}
#[derive(Default)]
struct Links {
    offline: Vec<&'static str>,
    sent: Vec<&'static str>,
}
impl Links {
    fn check(&self, service: &str) -> bool {
        !self.offline.iter().any(|s| {
            *s == service || *s == "all" || (*s == "network" && matches!(service, "Hub" | "Pi"))
        })
    }
    fn request(&mut self, service: &'static str) -> bool {
        if !self.check(service) {
            return false;
        }
        self.sent.push(service);
        true
    }
}
struct Sample {
    device: u8,
    generation: u8,
    at: u64,
    percent: u8,
}
struct Monitor {
    device: u8,
    generation: u8,
    remote: bool,
    reads: usize,
    last: Option<Sample>,
    filter: String,
}
impl Monitor {
    fn revoke_remote(&mut self) {
        self.remote = false;
        if self.device != 0 {
            self.switch(self.device)
        }
    }
    fn switch(&mut self, device: u8) {
        self.device = device;
        self.generation += 1;
        self.last = None
    }
    fn ingest(&mut self, s: Sample) {
        if s.device != self.device
            || s.generation != self.generation
            || (s.device != 0 && !self.remote)
        {
            return;
        }
        if self.last.as_ref().is_some_and(|x| x.at >= s.at) {
            return;
        }
        self.reads += 1;
        self.last = Some(s)
    }
    fn view(&self, now: u64, online: bool) -> (Status, Option<u8>) {
        if !online {
            return (Status::Offline, None);
        }
        match &self.last {
            None => (Status::Unknown, None),
            Some(s) if now.saturating_sub(s.at) > 5 => (Status::Stale, None),
            Some(s) => (Status::Current, Some(s.percent)),
        }
    }
}

#[test]
fn av13_local_operations() -> rusqlite::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let db = control(dir.path())?;
    db.execute("INSERT INTO audit VALUES ('previous')", [])?;
    for i in 0..65 {
        std::fs::write(dir.path().join(format!("{i}.dbx")), b"fixture").unwrap();
    }
    for down in ["Hub", "Pi", "model", "CLI", "Docker", "network", "all"] {
        let mut links = Links {
            offline: vec![down],
            ..Default::default()
        };
        for service in ["Hub", "Pi", "model", "CLI", "Docker"] {
            let available = links.request(service);
            assert_eq!(
                available,
                down != "all"
                    && down != service
                    && !(down == "network" && matches!(service, "Hub" | "Pi"))
            );
        }
        let sent = links.sent.clone();
        let mut local: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|s| s == "dbx"))
            .collect();
        local.sort();
        assert_eq!(
            local.chunks(32).map(|p| p.len()).collect::<Vec<_>>(),
            [32, 32, 1]
        );
        assert!(local.iter().all(|p| p.metadata().unwrap().len() == 7));
        let protected: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|s| s == "db"))
            .collect();
        assert_eq!(protected.len(), 1);
        assert_eq!(
            db.query_row("SELECT event FROM audit", [], |row| row.get::<_, String>(0))?,
            "previous"
        );
        let gate = Gate::default();
        let permit = gate.authorize();
        gate.revoke();
        assert!(!gate.accepts(permit), "{down}");
        let mut local_job = std::process::Command::new(env!("CARGO_BIN_EXE_fixture"))
            .arg("leaf")
            .current_dir(dir.path())
            .spawn()
            .unwrap();
        local_job.kill().unwrap();
        assert!(!local_job.wait().unwrap().success());
        links.offline.clear();
        assert!(links.check("Hub") && links.check("Pi"));
        assert_eq!(links.sent, sent);
    }
    Ok(())
}

#[test]
fn mn01_mn03_sources_and_freshness() {
    let mut m = Monitor {
        device: 0,
        generation: 0,
        remote: false,
        reads: 0,
        last: None,
        filter: "cpu".into(),
    };
    let sample = |device, generation, at, percent| Sample {
        device,
        generation,
        at,
        percent,
    };
    m.switch(1);
    m.ingest(sample(1, 1, 1, 9));
    assert_eq!(m.reads, 0);
    m.remote = true;
    m.ingest(sample(1, 1, 2, 17));
    assert_eq!(m.view(3, true), (Status::Current, Some(17)));
    assert_eq!(m.view(8, true), (Status::Stale, None));
    assert_eq!(m.view(8, false), (Status::Offline, None));
    m.switch(0);
    m.ingest(sample(1, 1, 9, 50));
    assert_eq!(m.view(9, true), (Status::Unknown, None));
    m.ingest(sample(0, 2, 10, 30));
    m.ingest(sample(0, 2, 10, 31));
    assert_eq!(m.view(10, true), (Status::Current, Some(30)));
    m.switch(1);
    m.ingest(sample(1, 1, 10, 99));
    assert_eq!(m.view(10, true), (Status::Unknown, None));
    m.ingest(sample(1, 3, 11, 45));
    m.revoke_remote();
    m.ingest(sample(1, 3, 11, 45));
    assert_eq!(m.view(11, true), (Status::Unknown, None));
    assert_eq!(m.reads, 3);
    assert_eq!(m.filter, "cpu");
}

#[test]
fn mn02_mn04_port_and_authority() {
    use std::io::Read;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (_server, _) = listener.accept().unwrap();
    client
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    assert!(client.read(&mut [0]).is_err());
    let resource = Gate::default();
    let content = Gate::default();
    let progress = Gate::default();
    let read = resource.authorize();
    let report = progress.authorize();
    assert!(resource.accepts(read));
    assert!(!content.accepts(read));
    assert!(!progress.accepts(read));
    assert!(progress.accepts(report));
    progress.revoke();
    assert!(resource.accepts(read));
    assert!(!progress.accepts(report));
    let summarize = |gpu: Option<u8>,
                     resident: bool,
                     inference: Option<bool>,
                     processes: usize,
                     reported: usize| {
        (
            gpu,
            if resident { inference } else { None },
            processes,
            reported,
        )
    };
    assert_eq!(
        summarize(None, true, Some(false), 3, 1),
        (None, Some(false), 3, 1)
    );
    assert_eq!(summarize(None, true, None, 3, 0), (None, None, 3, 0));
}
