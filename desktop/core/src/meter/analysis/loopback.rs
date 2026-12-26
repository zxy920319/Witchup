//! Full public command path against a synthetic loopback server. A port
//! already in use is never contacted. Keep the listener bound even if the
//! server thread fails to prevent accidental fall-through to a real service.
use super::*;
use crate::meter::execute;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener},
    time::{Duration, Instant},
};

fn serve(listener: TcpListener, expected: String, name: String) -> crate::Result<()> {
    let started = Instant::now();
    for index in 0..7 {
        let (mut socket, peer) = loop {
            if started.elapsed() > Duration::from_secs(12) {
                return Err("missing test request".into());
            }
            match listener.accept() {
                Ok(pair) => break pair,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(e) => return Err(e.into()),
            }
        };
        assert_eq!(peer.ip(), Ipv4Addr::LOCALHOST);
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut reader = BufReader::new(&socket);
        let mut header = String::new();
        loop {
            let at = header.len();
            assert!(reader.read_line(&mut header)? > 0 && header.len() <= 4096);
            if &header[at..] == "\r\n" {
                break;
            }
        }
        let length: usize = header
            .lines()
            .find_map(|s| s.strip_prefix("Content-Length: "))
            .unwrap()
            .parse()?;
        assert!(length <= 65536);
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        assert!(header.contains(&format!("Host: {}\r\n", listener.local_addr()?)));
        assert!(!header.to_ascii_lowercase().contains("authorization"));
        let mut status = "200 OK";
        let reply = if index == 6 {
            status = "503 Service Unavailable";
            json!({})
        } else if index % 3 == 2 {
            assert!(header.starts_with("POST /v1/chat/completions "));
            let payload: Value = serde_json::from_slice(&body)?;
            assert_eq!(payload["model"], name);
            assert_eq!(payload["messages"][1]["content"], expected);
            assert_eq!(payload["messages"][0]["content"], PROMPT);
            assert!(!payload.to_string().contains("PRIVATE"));
            let answer = json!({"items":[
                {"n":1,"group":1,"category":"开发","signal":"常规","confidence":80},
                {"n":2,"group":2,"category":"测试","signal":"必要回归","confidence":65}
            ]});
            json!({"model":name,"choices":[{"finish_reason":"stop",
                "message":{"role":"assistant","content":answer.to_string()}}]})
        } else {
            assert!(header.starts_with("GET /v1/models "));
            assert_eq!(length, 0);
            json!({"data":[{"id":name,"created":7}]})
        }
        .to_string();
        write!(
            socket,
            "HTTP/1.0 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )?;
    }
    Ok(())
}

#[test]
fn import_preview_analyze_correct_reopen_and_offline() -> crate::Result<()> {
    let Some(listener) = [1234, 8080]
        .into_iter()
        .find_map(|p| TcpListener::bind((Ipv4Addr::LOCALHOST, p)).ok())
    else {
        eprintln!(
            "SKIP local analysis: both approved compatible ports unavailable, no connections made"
        );
        return Ok(());
    };
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("PRIVATE-example.jsonl");
    let mut file = std::fs::File::create(&path)?;
    writeln!(
        file,
        "{}",
        json!({"type":"session_meta","payload":{"id":"PRIVATE-session"}})
    )?;
    for turn in 1..=2 {
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"user_message","message":"PRIVATE-content"}})
        )?;
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","payload":{"type":"function_call","name":"read_file","arguments":"PRIVATE-credential"}})
        )?;
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"token_count","info":{"response_id":format!("PRIVATE-resp-{turn}"),
         "model":"PRIVATE-model","last_token_usage":{"input_tokens":100,"cached_input_tokens":80,"output_tokens":20,"reasoning_output_tokens":5}}}})
        )?;
    }
    drop(file);
    let imported = execute(dir.path(), &json!({"action":"import"}), Some(&path))?;
    let preview = imported["preview"][0].as_str().unwrap().to_string();
    assert!(!preview.contains("PRIVATE"));
    assert_eq!(imported["totals"]["total"], 240);
    let session = &imported["session"];
    let name = format!("synthetic-meter-{}", std::process::id());
    let bound = listener.try_clone()?;
    let model = name.clone();
    let server = std::thread::spawn(move || serve(bound, preview, model));
    let run = |prior: &Value| {
        execute(
            dir.path(),
            &json!({"action":"analyze","session":session,
        "version":prior["version"],"model":name,"previewConfirmed":true,"endpoint":{"protocol":"compatible","port":port}}),
            None,
        )
    };
    let result = run(&imported)?;
    assert_eq!(result["totals"], imported["totals"]);
    assert_eq!(result["rows"][0]["issue"], "问题 1");
    assert_eq!(result["rows"][1]["issue"], "问题 2");
    assert!(
        result["rows"][1]["advice"]
            .as_str()
            .unwrap()
            .contains("必要回归")
    );
    let correction = json!({"action":"correct","session":session,"version":result["version"],
        "id":result["rows"][0]["id"],"issue":"PRIVATE-修正","category":"修复"});
    let edited = execute(dir.path(), &correction, None)?;
    let read = || {
        execute(
            dir.path(),
            &json!({"action":"read","session":session}),
            None,
        )
    };
    let restored = read()?;
    assert_eq!(restored, edited);
    let rerun = run(&restored)?;
    assert_eq!(rerun["rows"][0]["issue"], "PRIVATE-修正");
    assert_eq!(rerun["rows"][0]["manual"], true);
    assert_eq!(rerun["totals"], imported["totals"]);
    assert!(run(&rerun).is_err());
    assert_eq!(read()?, rerun);
    server.join().unwrap()?;
    drop(listener);
    eprintln!(
        "PASS isolated loopback preview, two inferences, manual override and offline preservation"
    );
    Ok(())
}
