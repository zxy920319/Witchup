use super::*;
use std::sync::Barrier;

#[test]
fn competing_entries_share_one_admission_and_one_receipt() -> Result<()> {
    for conflict in [false, true] {
        let root = tempfile::tempdir()?;
        let first = Ledger::open(root.path())?;
        let second = Ledger::open(root.path())?;
        let request = Intent {
            device: [1; 16],
            request: [2; 16],
            execution: [3; 16],
            snapshot: [4; 16],
            workspace: [5; 32],
            digest: [6; 32],
            lease: 1,
            expires: 4_102_444_800,
        };
        let other = if conflict {
            Intent {
                execution: [7; 16],
                digest: [8; 32],
                ..request
            }
        } else {
            request
        };
        let start = Barrier::new(2);
        let enter = |mut db: Ledger, key: Intent| {
            start.wait();
            db.admit(&key, true, || true)
        };
        let (left, right) = std::thread::scope(|s| {
            let a = s.spawn(|| enter(first, request));
            let b = s.spawn(|| enter(second, other));
            (a.join().unwrap(), b.join().unwrap())
        });
        let (winner, loser, retry) = match (left, right) {
            (Ok(Admission::New), retry) => (request, other, retry),
            (retry, Ok(Admission::New)) => (other, request, retry),
            _ => panic!("both entries failed"),
        };
        if conflict {
            assert_eq!(retry.unwrap_err().to_string(), "conflicting request");
        } else {
            assert_eq!(retry?, Admission::Existing("intent".into()));
        }
        let mut db = Ledger::open(root.path())?;
        assert!(db.admit(&winner, true, || false).is_err());
        if conflict {
            assert!(db.admit(&loser, true, || true).is_err())
        }
        assert_eq!(db.pending(&winner)?.len(), 1);
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM turn_events", [], |row| row
                .get::<_, i64>(0))?,
            1
        );
    }
    Ok(())
}
