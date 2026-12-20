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
