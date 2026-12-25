use super::*;

#[test]
#[ignore = "requires an explicitly selected local compatible model on loopback"]
fn offline_model_roundtrip() -> Result<()> {
    let endpoint = Endpoint {
        protocol: Protocol::Compatible,
        port: 8080,
    };
    let addr = endpoint.addr()?;
    let fixture = crate::names::env_var("WUMODE_TEST_LOCAL_MODEL", "WITCHUP_TEST_LOCAL_MODEL")?;
    let model = endpoint
        .models()?
        .into_iter()
        .find(|m| m.name == fixture)
        .ok_or("missing fixture")?;
    let s = Settings {
        endpoint,
        model,
        timeout: 120,
    };
    let messages = vec![
        json!({"role":"user","content":"Return only the JSON object {\"sum\":5} for 2+3. /no_think"}),
    ];
    let answer = s.chat(addr, messages, || true)?;
    assert_eq!(serde_json::from_str::<Value>(&answer)?, json!({"sum":5}));
    let temp = tempfile::tempdir()?;
    s.save(temp.path())?;
    let restored = settings(temp.path())?.ok_or("missing saved provider")?;
    let history = VecDeque::new();
    let assessment = restored.infer(
        addr,
        Input {
            facts: Facts::Inventory {
                files: 3,
                bytes: 42,
                allocated: None,
                links: 0,
                errors: 1,
                offline: 0,
                excluded: 2,
            },
            history: &history,
            question: "本次结果是否完整？",
        },
        || true,
    )?;
    assert!(assessment.valid());
    Ok(())
}
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

fn serve(native: bool, status: u16, missing: bool) -> (SocketAddr, std::thread::JoinHandle<()>) {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap();
    let task = std::thread::spawn(move || {
        for round in 0..2 {
            let (mut peer, _) = socket.accept().unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut reader = BufReader::new(&mut peer);
            let mut len = 0;
            let first = Read::by_ref(&mut reader).lines().next().unwrap().unwrap();
            for line in Read::by_ref(&mut reader).lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                assert!(!line.to_lowercase().contains("authorization"));
                if let Some(n) = line.strip_prefix("Content-Length: ") {
                    len = n.parse::<usize>().unwrap()
                }
            }
            let reply = if round == 0 {
                assert_eq!(len, 0);
                if native {
                    assert_eq!(first, "GET /api/tags HTTP/1.0");
                    json!({"models":[{"name":if missing{"removed"}else{"demo"},"digest":"abc"},{"name":"skip:cloud","digest":"x"}]})
                } else {
                    assert_eq!(first, "GET /v1/models HTTP/1.0");
                    json!({"data":[{"id":if missing{"removed"}else{"demo"},"created":42}]})
                }
            } else {
                let mut bytes = vec![0; len];
                reader.read_exact(&mut bytes).unwrap();
                let data: Value = serde_json::from_slice(&bytes).unwrap();
                let messages = data["messages"].as_array().unwrap();
                assert_eq!(messages.len(), 3);
                assert_eq!(data["stream"], false);
                assert_eq!(messages[2]["content"], "本次结果是否完整");
                let facts: Value =
                    serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
                assert_eq!(
                    facts,
                    json!({"Inventory":{"files":3,"bytes":42,"allocated":null,"links":0,"errors":1,"offline":0,"excluded":2}})
                );
                let message = json!({"role":"assistant","content":json!({"decision":"核对","evidence":"3 项","limits":"1 错误","next":"再扫描"}).to_string()});
                if native {
                    assert_eq!(first, "POST /api/chat HTTP/1.0");
                    json!({"model":"demo","done":true,"message":message})
                } else {
                    assert_eq!(first, "POST /v1/chat/completions HTTP/1.0");
                    json!({"model":"demo","choices":[{"message":message,"finish_reason":"stop"}]})
                }
            };
            write!(peer, "HTTP/1.0 {status} status\r\n\r\n{reply}").unwrap();
            if missing || status != 200 {
                break;
            }
        }
    });
    (addr, task)
}
#[test]
fn both_transports_and_failures() -> Result<()> {
    let state = tempfile::tempdir()?;
    assert!(settings(state.path())?.is_none());
    for native in [true, false] {
        let mut chosen = Settings {
            endpoint: Endpoint {
                protocol: if native {
                    Protocol::Ollama
                } else {
                    Protocol::Compatible
                },
                port: if native { 11434 } else { 1234 },
            },
            model: Model {
                name: "demo".into(),
                identity: if native { "abc" } else { "42" }.into(),
            },
            timeout: 10,
        };
        chosen.save(state.path())?;
        assert!(settings(state.path())? == Some(chosen.clone()));
        let history = VecDeque::new();
        let ask = |addr| {
            chosen.infer(
                addr,
                Input {
                    facts: Facts::Inventory {
                        files: 3,
                        bytes: 42,
                        allocated: None,
                        links: 0,
                        errors: 1,
                        offline: 0,
                        excluded: 2,
                    },
                    history: &history,
                    question: "本次结果是否完整",
                },
                || true,
            )
        };
        for (status, missing) in [(200, false), (401, false), (200, true)] {
            let (addr, peer) = serve(native, status, missing);
            let answer = ask(addr);
            peer.join().unwrap();
            assert_eq!(answer.is_ok(), status == 200 && !missing);
            assert!(ask(addr).is_err());
        }
        chosen.endpoint.port = 81;
        assert!(chosen.save(state.path()).is_err());
    }
    assert!(
        serde_json::from_str::<Endpoint>(
            r#"{"protocol":"ollama","port":11434,"url":"https://example.org"}"#
        )
        .is_err()
    );
    Ok(())
}
#[test]
#[ignore = "explicit local model list only; no prompts or model names printed"]
fn local_availability() -> Result<()> {
    let models = Endpoint {
        protocol: Protocol::Ollama,
        port: 11434,
    }
    .models()?;
    println!("available local models={}", models.len());
    Ok(())
}
#[test]
fn bound_summary_and_revocation() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let db = store::control(dir)?;
    db.execute_batch(
        "INSERT INTO scans(id,status,files,bytes) VALUES(1,'complete',1,42);
 INSERT INTO baselines(id,scope) VALUES(1,randomblob(32));",
    )?;
    store::inventory(dir)?.execute_batch("INSERT INTO entries VALUES (1,'private-marker.gguf',42,42,'model',zeroblob(32)); INSERT INTO checkpoint VALUES(1,1,42);")?;
    assert!(Conversation::start(dir, 1).is_err());
    let mut chosen = Settings {
        endpoint: Endpoint {
            protocol: Protocol::Ollama,
            port: 11434,
        },
        model: Model {
            name: "sample".into(),
            identity: "first".into(),
        },
        timeout: 10,
    };
    chosen.save(dir)?;
    let selected = Conversation::start(dir, 1)?;
    let data = serde_json::to_string(&selected.facts)?;
    assert!(!data.contains("private-marker") && data.contains("42"));
    chosen.model.identity = "second".into();
    chosen.save(dir)?;
    assert!(selected.ask(dir, "question", || true).is_err());
    let current = Conversation::start(dir, 1)?;
    db.execute("UPDATE scans SET started=unixepoch()-600 WHERE id=1", [])?;
    assert!(current.ask(dir, "expired", || true).is_err());
    assert!(Conversation::start(dir, 1).is_err());
    db.execute("UPDATE scans SET started=unixepoch() WHERE id=1", [])?;
    db.execute(
        "INSERT INTO scans(id,status,files,bytes) VALUES(2,'partial',0,0)",
        [],
    )?;
    assert!(Conversation::start(dir, 1).is_err());
    Ok(())
}
#[test]
fn removed_or_replaced_explanation_model_cannot_receive_a_prompt() -> Result<()> {
    for native in [true, false] {
        for replaced in [true, false] {
            let chosen = Settings {
                endpoint: Endpoint {
                    protocol: if native {
                        Protocol::Ollama
                    } else {
                        Protocol::Compatible
                    },
                    port: if native { 11434 } else { 1234 },
                },
                model: Model {
                    name: "review-only".into(),
                    identity: if native { "abc" } else { "42" }.into(),
                },
                timeout: 5,
            };
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let addr = listener.local_addr()?;
            let requesting = std::thread::spawn(move || {
                chosen
                    .chat(
                        addr,
                        vec![json!({"role":"user","content":"not sent"})],
                        || true,
                    )
                    .err()
                    .map(|e| e.to_string())
            });
            listener.set_nonblocking(true)?;
            let start = Instant::now();
            let (mut client, _) = loop {
                match listener.accept() {
                    Ok(pair) => break pair,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(5)
                            && !requesting.is_finished() =>
                    {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => return Err(e.into()),
                }
            };
            client.set_nonblocking(false)?;
            client.set_read_timeout(Some(Duration::from_secs(3)))?;
            let mut reader = BufReader::new(&mut client);
            let mut line = String::new();
            reader.read_line(&mut line)?;
            assert_eq!(
                line,
                if native {
                    "GET /api/tags HTTP/1.0\r\n"
                } else {
                    "GET /v1/models HTTP/1.0\r\n"
                }
            );
            for header in reader.lines() {
                let header = header?;
                if header.is_empty() {
                    break;
                }
                assert!(!header.to_ascii_lowercase().contains("authorization"));
            }
            let name = if replaced { "review-only" } else { "removed" };
            let data = if native {
                json!({"models":[{"name":name,"digest":"different"}]})
            } else {
                json!({"data":[{"id":name,"created":43}]})
            };
            write!(client, "HTTP/1.0 200 OK\r\n\r\n{data}")?;
            drop(client);
            assert_eq!(requesting.join().unwrap().as_deref(), Some("missing model"));
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
    }
    Ok(())
}
#[test]
fn separate_provider_identity_and_recovery() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let mut profile = Settings {
        endpoint: Endpoint {
            protocol: Protocol::Ollama,
            port: 11434,
        },
        model: Model {
            name: "inventory".into(),
            identity: "i".into(),
        },
        timeout: 10,
    };
    profile.save(dir)?;
    assert!(settings_for(dir, Purpose::Review)?.is_none());
    profile.endpoint = Endpoint {
        protocol: Protocol::Compatible,
        port: 1234,
    };
    profile.model.name = "review".into();
    profile.timeout = 30;
    profile.save_for(dir, Purpose::Review)?;
    assert!(settings_for(dir, Purpose::Review)? == Some(profile.clone()));
    assert_eq!(settings(dir)?.unwrap().model.name, "inventory");
    profile.endpoint.port = 3210;
    assert!(profile.save_for(dir, Purpose::Review).is_err());
    assert_eq!(
        settings_for(dir, Purpose::Review)?.unwrap().endpoint.port,
        1234
    );
    db(dir)?.execute(
        "UPDATE review_setting SET sealed=(SELECT sealed FROM explanation_setting WHERE id=1)",
        [],
    )?;
    assert!(settings_for(dir, Purpose::Review).is_err());
    assert_eq!(settings(dir)?.unwrap().timeout, 10);
    Ok(())
}
