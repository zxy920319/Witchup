use super::*;

/// Compare only the pair used for the published delta. Never fall back to a
/// different retained index if the original baseline has expired.
pub fn directory_changes(dir: &Path, id: i64, root: &str) -> Result<Vec<(String, i64)>> {
    compare(dir, id, root, false)
}
pub fn growing_files(dir: &Path, id: i64) -> Result<Vec<(String, i64)>> {
    compare(dir, id, "", true)
}
fn compare(dir: &Path, id: i64, root: &str, files_only: bool) -> Result<Vec<(String, i64)>> {
    if id <= 0 || root.len() > 256 || root.contains(['\\', '/', ':', '\0']) {
        return Err("invalid range".into());
    }
    let db = control(dir)?;
    let (old, files, bytes, delta): (i64, u64, u64, i64) = db.query_row(
        "WITH eligible AS (
           SELECT id,files,bytes,delta,policy,scope FROM scans JOIN baselines USING(id)
           JOIN scan_policy USING(id) WHERE status='complete' AND errors=0 AND offline=0 AND links=0
         )
         SELECT a.id,a.files,a.bytes,b.delta FROM eligible a JOIN eligible b USING(scope,policy)
         WHERE b.id=?1 AND a.id<b.id AND b.delta IS NOT NULL ORDER BY a.id DESC LIMIT 1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let key = if root.is_empty() {
        String::new()
    } else {
        format!("{root}\\")
    };
    snapshot(dir, id, true, |tx| {
        // Check both sets even for a single drive within a multi-drive scan.
        let intact:bool=tx.query_row(
            "SELECT count(*)=2 FROM checkpoint c WHERE
             ((run=?1 AND files=?3 AND bytes=?4) OR (run=?2 AND bytes=?4+?5))
             AND (SELECT count(*)=c.files AND count(bytes)=c.files AND coalesce(sum(bytes),0)=c.bytes
                  FROM entries e WHERE e.run=c.run)",
            params![old,id,files,bytes,delta],|r|r.get(0))?;
        if !intact {
            return Err("baseline unavailable".into());
        }
        if files_only {
            let mut query = tx.prepare(
                "SELECT path,sum(CASE run WHEN ?1 THEN -bytes ELSE bytes END) AS net FROM entries
                WHERE run IN (?1,?2) GROUP BY path HAVING net>0 ORDER BY net DESC,path LIMIT 50",
            )?;
            return Ok(query
                .query_map(params![old, id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?);
        }
        let mut stmt=tx.prepare(
            r"WITH paths AS (
               SELECT substr(path,length(?3)+1) AS tail, CASE run WHEN ?1 THEN -bytes ELSE bytes END AS amount
               FROM entries WHERE run IN (?1,?2) AND instr(path,?3)=1
             )
             SELECT CASE WHEN instr(tail,'\')=0 THEN '' ELSE substr(tail,1,instr(tail,'\')-1) END AS folder,
                    sum(amount) AS net FROM paths GROUP BY folder HAVING net<>0
             ORDER BY abs(net) DESC,folder LIMIT 32")?;
        Ok(stmt
            .query_map(params![old, id, key], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    })
}

#[test]
fn compares_matching_complete_indexes_only() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    control(dir)?.execute_batch("
        INSERT INTO scans(id,status,files,bytes) VALUES(1,'complete',2,9),(2,'partial',0,0),(3,'complete',0,0),(4,'complete',2,10);
        INSERT INTO scan_policy VALUES(1,4),(2,4),(3,4),(4,4);
        INSERT INTO baselines(id,scope,delta) VALUES(1,x'01',NULL),(2,x'01',NULL),(3,x'02',NULL),(4,x'01',1);")?;
    let idx = inventory(dir)?;
    idx.execute_batch(
        r"INSERT INTO entries(run,path,bytes,category) VALUES
        (1,'C\gone\x',6,'other'),(1,'D\a',3,'other'),(4,'D\a',5,'other'),(4,'C\new\b',5,'other'); INSERT INTO checkpoint VALUES(1,2,9),(4,2,10);",
    )?;
    assert_eq!(
        directory_changes(dir, 4, "")?,
        vec![("D".into(), 2), ("C".into(), -1)]
    );
    assert_eq!(
        directory_changes(dir, 4, "C")?,
        vec![("gone".into(), -6), ("new".into(), 5)]
    );
    assert_eq!(
        growing_files(dir, 4)?,
        vec![(r"C\new\b".into(), 5), (r"D\a".into(), 2)]
    );
    assert!(directory_changes(dir, 2, "").is_err());
    idx.execute("DELETE FROM entries WHERE run=1", [])?;
    assert!(directory_changes(dir, 4, "").is_err());
    Ok(())
}
