use std::{
    cell::Cell,
    time::{Duration, Instant},
};
use witchup_core::{Result, explanation::*};
fn home() -> Selection {
    Selection {
        source: Source::Home,
        device: [1; 16],
        project: [2; 16],
        target: [3; 16],
        repository: None,
        provider: [4; 16],
        route: ModelRoute {
            endpoint: [6; 16],
            model: [7; 16],
            protocol: Protocol::Ollama,
            purpose: Purpose::Explain,
            authentication: Authentication::NoKeyRequired,
            destination: Destination::VerifiedLocal,
            approved_external: None,
            revision: 1,
        },
        grant: [5; 16],
    }
}
fn cpu() -> Facts {
    Facts::Cpu {
        samples: 5,
        latest: 12.,
        median: 14.,
        peak: 50.,
    }
}
fn select() -> Result<Explanation> {
    let now = Instant::now();
    Explanation::select(home(), cpu(), now, now + Duration::from_secs(60))
}
fn answer() -> Result<Assessment> {
    Ok(Assessment {
        decision: "review".into(),
        evidence: "12".into(),
        limits: "unknown".into(),
        next: "check".into(),
    })
}
#[test]
fn local_proxy_does_not_authorize_forwarding_or_tool_credentials() -> Result<()> {
    let base = home().route;
    for (route, reason) in [
        (
            ModelRoute {
                destination: Destination::Unknown,
                ..base
            },
            "unverified",
        ),
        (
            ModelRoute {
                destination: Destination::External([8; 16]),
                ..base
            },
            "egress denied",
        ),
        (
            ModelRoute {
                destination: Destination::External([8; 16]),
                approved_external: Some([9; 16]),
                ..base
            },
            "egress denied",
        ),
        (
            ModelRoute {
                authentication: Authentication::Missing,
                ..base
            },
            "credential missing",
        ),
        (
            ModelRoute {
                authentication: Authentication::HarnessLogin,
                ..base
            },
            "tool login",
        ),
        (
            ModelRoute {
                purpose: Purpose::TicketReview,
                ..base
            },
            "wrong model purpose",
        ),
        (
            ModelRoute {
                purpose: Purpose::DelegatedRun,
                ..base
            },
            "wrong model purpose",
        ),
    ] {
        let current = Selection { route, ..home() };
        let now = Instant::now();
        let err = Explanation::select(current, cpu(), now, now + Duration::from_secs(60))
            .err()
            .unwrap();
        assert!(err.to_string().contains(reason));
        let context = select()?;
        assert!(
            context
                .ask("q", || Some(current), |_| panic!("unexpected model call"))
                .is_err()
        );
        assert!(
            context
                .ask("q", || Some(home()), |_| panic!("silent fallback"))
                .is_err()
        );
    }
    Ok(())
}
#[test]
fn endpoint_permission_alone_never_sends_a_question() -> Result<()> {
    let mut selected = home();
    selected.route.destination = Destination::External([8; 16]);
    selected.route.approved_external = Some([8; 16]);
    let now = Instant::now();
    let session = Explanation::select(selected, cpu(), now, now + Duration::from_secs(60))?;
    let called = Cell::new(false);
    let result = session.ask(
        "without review",
        || Some(selected),
        |_| {
            called.set(true);
            answer()
        },
    );
    assert!(!called.get(), "destination reused without message approval");
    assert!(result.is_err());
    session.ask_reviewed(
        "first",
        || Some(selected),
        |key, input, until| {
            assert!(key == selected && until == now + Duration::from_secs(60));
            assert!(input.history.is_empty());
            assert_eq!(input.question, "first");
            assert!(matches!(input.facts, Facts::Cpu { samples: 5, .. }));
            true
        },
        |input| {
            assert_eq!(input.question, "first");
            answer()
        },
    )?;
    assert!(
        session
            .ask(
                "unreviewed follow-up",
                || Some(selected),
                |_| panic!("reused approval")
            )
            .is_err()
    );
    assert!(
        session
            .ask_reviewed(
                "declined",
                || Some(selected),
                |_, input, _| {
                    assert_eq!(input.history.len(), 1);
                    assert_eq!(input.history[0].question, "first");
                    false
                },
                |_| panic!("sent after decline")
            )
            .is_err()
    );
    session.ask_reviewed(
        "approved follow-up",
        || Some(selected),
        |_, _, _| true,
        |input| {
            assert_eq!(input.history.len(), 1);
            assert_eq!(input.history[0].question, "first");
            answer()
        },
    )?;
    Ok(())
}
#[test]
fn pending_review_cannot_outlive_a_device_switch_or_revocation() -> Result<()> {
    let mut selected = home();
    selected.route.destination = Destination::External([8; 16]);
    selected.route.approved_external = Some([8; 16]);
    for changed in [
        None,
        Some(Selection {
            device: [9; 16],
            ..selected
        }),
        Some(Selection {
            grant: [10; 16],
            ..selected
        }),
        Some(selected),
    ] {
        let now = Instant::now();
        let session = Explanation::select(selected, cpu(), now, now + Duration::from_secs(60))?;
        let current = Cell::new(Some(selected));
        let reviewed = Cell::new(false);
        let result = session.ask_reviewed(
            "pending",
            || current.get(),
            |_, _, _| {
                reviewed.set(true);
                assert!(
                    session
                        .ask_reviewed(
                            "parallel",
                            || current.get(),
                            |_, _, _| panic!("second review"),
                            |_| panic!()
                        )
                        .is_err()
                );
                if changed == Some(selected) {
                    session.clear();
                } else {
                    current.set(changed);
                }
                true
            },
            |_| panic!("late approval sent"),
        );
        assert!(reviewed.get() && result.is_err());
        assert!(
            session
                .ask_reviewed(
                    "retry",
                    || Some(selected),
                    |_, _, _| panic!("closed"),
                    |_| panic!()
                )
                .is_err()
        );
    }
    Ok(())
}
#[test]
fn approval_after_the_grant_deadline_never_reaches_inference() -> Result<()> {
    let mut selected = home();
    selected.route.destination = Destination::External([8; 16]);
    selected.route.approved_external = Some([8; 16]);
    let now = Instant::now();
    let deadline = now + Duration::from_millis(150);
    let session = Explanation::select(selected, cpu(), now, deadline)?;
    let reviewed = Cell::new(false);
    let result = session.ask_reviewed(
        "pending",
        || Some(selected),
        |_, _, until| {
            assert_eq!(until, deadline);
            reviewed.set(true);
            std::thread::sleep(until.saturating_duration_since(Instant::now()));
            true
        },
        |_| panic!("expired approval sent"),
    );
    assert!(reviewed.get() && result.is_err());
    Ok(())
}
#[test]
fn scoped_external_response_is_discarded_on_route_change() -> Result<()> {
    let base = ModelRoute {
        protocol: Protocol::OpenAiCompatible,
        authentication: Authentication::ProtectedReference([1; 16]),
        destination: Destination::External([8; 16]),
        approved_external: Some([8; 16]),
        ..home().route
    };
    let selected = Selection {
        route: base,
        ..home()
    };
    for route in [
        ModelRoute {
            endpoint: [9; 16],
            ..base
        },
        ModelRoute {
            model: [9; 16],
            ..base
        },
        ModelRoute {
            revision: 2,
            ..base
        },
        ModelRoute {
            authentication: Authentication::ProtectedReference([2; 16]),
            ..base
        },
        ModelRoute {
            approved_external: None,
            ..base
        },
        ModelRoute {
            protocol: Protocol::Ollama,
            ..base
        },
    ] {
        let now = Instant::now();
        let context = Explanation::select(selected, cpu(), now, now + Duration::from_secs(60))?;
        let current = Cell::new(selected);
        context.ask_reviewed("first", || Some(selected), |_, _, _| true, |_| answer())?;
        let sent = Cell::new(false);
        assert!(
            context
                .ask_reviewed(
                    "later",
                    || Some(current.get()),
                    |_, _, _| true,
                    |_| {
                        sent.set(true);
                        current.set(Selection { route, ..selected });
                        answer()
                    }
                )
                .is_err()
        );
        assert!(sent.get());
        assert!(
            context
                .ask_reviewed(
                    "retry",
                    || Some(selected),
                    |_, _, _| panic!("closed"),
                    |_| panic!("closed")
                )
                .is_err()
        );
    }
    Ok(())
}
#[test]
fn first_snapshot_last_three_pairs_and_clear() -> Result<()> {
    for _ in 0..2 {
        let session = select()?;
        for (i, n) in [0, 2, 4, 6, 6].into_iter().enumerate() {
            session.ask(
                &format!("q{i}"),
                || Some(home()),
                |input| {
                    assert_eq!(input.history.len() * 2, n);
                    assert!(matches!(input.facts, Facts::Cpu { latest: 12., .. }));
                    for (j, pair) in input.history.iter().enumerate() {
                        assert_eq!(pair.question, format!("q{}", i - n / 2 + j));
                        assert_eq!(pair.answer.evidence, "12")
                    }
                    answer()
                },
            )?;
        }
        session.clear();
        assert!(
            session
                .ask("closed", || Some(home()), |_| panic!())
                .is_err()
        );
    }
    Ok(())
}
#[test]
fn stale_or_changed_context_cannot_be_reused() -> Result<()> {
    let now = Instant::now();
    let until = now + Duration::from_secs(60);
    assert!(Explanation::select(home(), cpu(), now - Duration::from_secs(600), until).is_err());
    assert!(Explanation::select(home(), cpu(), now, now).is_err());
    for changed in [
        None,
        Some(Selection {
            source: Source::Vault,
            ..home()
        }),
        Some(Selection {
            device: [9; 16],
            ..home()
        }),
        Some(Selection {
            project: [9; 16],
            ..home()
        }),
        Some(Selection {
            target: [9; 16],
            ..home()
        }),
        Some(Selection {
            grant: [9; 16],
            ..home()
        }),
        Some(Selection {
            provider: [9; 16],
            ..home()
        }),
    ] {
        let s = select()?;
        let current = Cell::new(Some(home()));
        assert!(
            s.ask(
                "first",
                || current.get(),
                |_| {
                    current.set(changed);
                    answer()
                }
            )
            .is_err()
        );
        assert!(s.ask("again", || Some(home()), |_| panic!()).is_err());
    }
    let repo = Selection {
        source: Source::Vault,
        repository: Some([7; 16]),
        ..home()
    };
    let facts = Facts::Repository {
        conflicts: 1,
        staged: 1,
        ahead: None,
        behind: None,
    };
    let s = Explanation::select(repo, facts, now, until)?;
    s.ask("initial", || Some(repo), |_| answer())?;
    assert!(
        s.ask(
            "different",
            || Some(Selection {
                repository: Some([8; 16]),
                ..repo
            }),
            |_| panic!()
        )
        .is_err()
    );
    assert!(s.ask("old", || Some(repo), |_| panic!()).is_err());
    Ok(())
}
#[test]
fn pending_close_timeout_and_bad_response() -> Result<()> {
    let s = select()?;
    assert!(
        s.ask(&"q".repeat(601), || Some(home()), |_| panic!())
            .is_err()
    );
    assert!(
        s.ask(
            "bad",
            || Some(home()),
            |_| Ok(Assessment {
                limits: String::new(),
                ..answer()?
            })
        )
        .is_err()
    );
    assert!(
        s.ask(
            "one",
            || Some(home()),
            |input| {
                assert!(input.history.is_empty());
                assert!(s.ask("two", || Some(home()), |_| panic!()).is_err());
                s.clear();
                answer()
            }
        )
        .is_err()
    );
    let now = Instant::now();
    let s = Explanation::select(home(), cpu(), now, now + Duration::from_millis(100))?;
    assert!(
        s.ask(
            "late",
            || Some(home()),
            |_| {
                std::thread::sleep(Duration::from_millis(120));
                answer()
            }
        )
        .is_err()
    );
    Ok(())
}
#[test]
fn question_and_each_field_at_limits() -> Result<()> {
    let session = select()?;
    let text = "测".repeat(500);
    session.ask(
        &"问".repeat(600),
        || Some(home()),
        |_| {
            Ok(Assessment {
                decision: text.clone(),
                evidence: text.clone(),
                limits: text.clone(),
                next: text.clone(),
            })
        },
    )?;
    for slot in 0..4 {
        assert!(
            session
                .ask(
                    "bad",
                    || Some(home()),
                    |_| {
                        let mut value = answer()?;
                        *[
                            &mut value.decision,
                            &mut value.evidence,
                            &mut value.limits,
                            &mut value.next,
                        ][slot] = "测".repeat(501);
                        Ok(value)
                    }
                )
                .is_err()
        );
    }
    session.ask(
        "check",
        || Some(home()),
        |input| {
            assert_eq!(input.history.len(), 1);
            answer()
        },
    )?;
    Ok(())
}
#[test]
fn five_evidence_scopes_reject_expiry_and_target_changes() -> Result<()> {
    let now = Instant::now();
    let vault = Selection {
        source: Source::Vault,
        ..home()
    };
    let repo = Selection {
        repository: Some([7; 16]),
        ..vault
    };
    let inventory = |files| Facts::Inventory {
        files,
        bytes: 20,
        allocated: None,
        excluded: 0,
        links: 0,
        offline: 0,
        errors: 0,
    };
    let project = |ahead, behind| Facts::Repository {
        conflicts: 1,
        staged: 2,
        ahead,
        behind,
    };
    let sensor = |samples, age_seconds| Facts::Sensor {
        unit: "°C",
        samples,
        latest: 12.,
        median: 14.,
        peak: 50.,
        age_seconds,
    };
    let device = |recent, historical| Facts::Device {
        authorized: 1,
        recent,
        historical,
    };
    let start = |key, facts, captured| {
        Explanation::select(key, facts, captured, now + Duration::from_secs(60))
    };
    for (key, facts) in [
        (vault, inventory(4)),
        (repo, project(Some(1), Some(0))),
        (home(), cpu()),
        (home(), sensor(5, 0)),
        (home(), device(1, 0)),
    ] {
        assert!(start(key, facts, now - Duration::from_secs(601)).is_err());
        let session = start(key, facts, now)?;
        session.ask(
            "current",
            || Some(key),
            |input| {
                assert!(input.facts == facts);
                answer()
            },
        )?;
        let other = Selection {
            target: [9; 16],
            ..key
        };
        assert!(
            session
                .ask("changed", || Some(other), |_| panic!())
                .is_err()
        );
        assert!(session.ask("again", || Some(key), |_| panic!()).is_err());
    }
    assert!(start(vault, inventory(0), now).is_err());
    assert!(start(repo, project(None, None), now).is_ok());
    for sparse in [
        Facts::Cpu {
            samples: 2,
            latest: 12.,
            median: 14.,
            peak: 50.,
        },
        sensor(0, 0),
        sensor(1, 86401),
        device(0, 0),
        device(1, 1),
    ] {
        assert!(start(home(), sparse, now).is_err());
    }
    Ok(())
}
