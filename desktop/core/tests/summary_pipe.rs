use std::{
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};
use wumode_core::{
    client::summary,
    monitor::{Local, Scope},
};

#[test]
fn repeated_one_shot_queries_follow_monitor_consent() {
    if let Ok(server) = wumode_core::names::env_var("WUMODE_SUMMARY_FIXTURE_PID", "WITCHUP_SUMMARY_FIXTURE_PID") {
        std::process::exit(summary::run(server.parse().unwrap()));
    }
    let local = Arc::new(Mutex::new(Local::default()));
    let owner = local.clone();
    std::thread::spawn(move || summary::serve(|| Some(summary::reading(&owner))));
    let query = |expect: i32| {
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "repeated_one_shot_queries_follow_monitor_consent",
                "--nocapture",
            ])
            .env(
                "WUMODE_SUMMARY_FIXTURE_PID",
                std::process::id().to_string(),
            )
            .output()
            .unwrap();
        let text = String::from_utf8(result.stdout).unwrap();
        assert_eq!(result.status.code(), Some(expect), "{text}");
        let start = text.find('{').unwrap();
        serde_json::from_str::<serde_json::Value>(&text[start..]).unwrap()
    };
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(query(41)["error"], "denied");
    let mut m = local.lock().unwrap();
    let generation = m.start_with(Scope::default());
    let sample = m.read(generation).unwrap();
    drop(m);
    for _ in 0..3 {
        let answer = query(0);
        assert_eq!(answer["atMs"], sample.at_ms);
        assert_eq!(answer.as_object().unwrap().len(), 9);
        assert_eq!(answer["version"], 1);
        assert_eq!(answer["device"], "local");
        assert!(answer.get("services").is_none());
    }
    local.lock().unwrap().stop();
    assert_eq!(query(41)["error"], "denied");
}
