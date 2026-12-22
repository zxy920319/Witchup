use rusqlite::Connection;
use std::fs;
use witchup_core::{Result, recover};

#[test]
fn startup_leaves_retired_transfers_inert() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    recover(root)?;
    let open = || Connection::open(root.join("witchup.db"));
    let db = open()?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name IN ('staging_items','cache_rehearsal')",
            [],
            |row| row.get::<_, i64>(0)
        )?,
        0
    );
    db.execute_batch("CREATE TABLE staging_items(plan BLOB NOT NULL,item BLOB NOT NULL,phase TEXT NOT NULL,object BLOB,PRIMARY KEY(plan,item));
    INSERT INTO staging_items VALUES(x'01',x'02','intent',NULL),(x'01',x'03','verified',x'04'),(x'01',x'05','queued',NULL);
    CREATE TABLE cache_rehearsal(source BLOB PRIMARY KEY,plan BLOB NOT NULL);
    INSERT INTO cache_rehearsal VALUES(x'01',x'02');")?;
    drop(db);
    let files = [
        ("source", "original"),
        ("complete", "original"),
        ("partial", "orig"),
    ];
    for (name, data) in files {
        fs::write(root.join(name), data)?;
    }
    for _ in 0..2 {
        recover(root)?;
        for (name, data) in files {
            assert_eq!(fs::read(root.join(name))?, data.as_bytes());
        }
        let db = open()?;
        assert_eq!(db.query_row("SELECT group_concat(phase, ',') FROM (SELECT phase FROM staging_items ORDER BY item)", [], |r| r.get::<_,String>(0))?, "intent,verified,queued");
        assert_eq!(
            db.query_row(
                "SELECT hex(plan) FROM cache_rehearsal WHERE source=x'01'",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "02"
        );
    }
    Ok(())
}
