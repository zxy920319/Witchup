use super::*;
use std::cell::Cell;
#[test]
#[ignore = "explicit read-only local Docker inventory, aggregate counts only"]
fn local_pipe() -> Result<()> {
    let state = inventory(|| true)?;
    println!("rows={} groups={}", state.rows.len(), state.totals.len());
    Ok(())
}

#[test]
fn guarded_actions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let removed = Cell::new(false);
    let referenced = Cell::new(false);
    let changed = Cell::new(false);
    let caches = Cell::new(vec![719, 721]);
    let q = |a: &[&str]| -> Result<String> {
        let result = match a {
            ["info", ..] => "engine-123",
            ["ps", "-a", ..] => return Ok(format!("{}\tbusy\t45MB\trunning\n", "a".repeat(64))),
            ["image", "ls", ..] => "",
            ["volume", "ls", ..] => {
                if removed.get() {
                    ""
                } else {
                    "generated\tgenerated\t-\tlocal\n"
                }
            }
            ["volume", "inspect", ..] => {
                if changed.get() {
                    "2026-02-01"
                } else {
                    "2026-01-01"
                }
            }
            ["ps", "-aq", "--filter", "volume=generated"] => {
                if referenced.get() {
                    "in-use"
                } else {
                    ""
                }
            }
            ["volume", "rm", "generated"] => {
                assert!(!removed.replace(true));
                "generated"
            }
            ["system", "df", ..] => "Build Cache\t2\t10MB\t10MB\n",
            ["builder", "prune", "--filter", "until=720h", "--force"] => {
                let mut ages = caches.take();
                ages.retain(|age| *age <= 720);
                caches.set(ages);
                "ok"
            }
            _ => panic!("unexpected command"),
        };
        Ok(result.to_owned())
    };
    let view = inspect(&q)?;
    let run = |index, yes| view.perform(&q, dir, index, &|| true, |_| yes);
    assert!(run(Some(0), true).is_err());
    referenced.set(true);
    assert!(run(Some(1), true).is_err());
    referenced.set(false);
    assert_eq!(run(Some(1), false)?, "cancelled");
    assert!(
        view.perform(&q, dir, Some(1), &|| true, |_| {
            changed.set(true);
            true
        })
        .is_err()
    );
    assert!(!removed.get());
    assert!(run(Some(1), true).is_err());
    changed.set(false);
    assert_eq!(run(None, false)?, "cancelled");
    assert_eq!(caches.replace(vec![719, 721]), [719, 721]);
    assert_eq!(run(None, true)?, "pruned");
    assert_eq!(caches.take(), [719]);
    assert!(!removed.get());
    assert_eq!(run(Some(1), true)?, "removed");
    assert!(removed.get());
    assert!(run(Some(1), true).is_err());
    assert!(inspect(&|_| Err("offline".into())).is_err());
    Ok(())
}
