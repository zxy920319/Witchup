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
        context.ask("first", || Some(selected), |_| answer())?;
        assert!(
            context
                .ask(
                    "later",
                    || Some(current.get()),
                    |_| {
                        current.set(Selection { route, ..selected });
                        answer()
                    }
                )
                .is_err()
        );
        assert!(
            context
                .ask("retry", || Some(selected), |_| panic!("closed"))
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
