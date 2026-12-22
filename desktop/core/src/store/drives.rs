//! A negative id denotes the read-only, per-drive view anchored at a real scan.
//! Never expose it to operations requiring a live file grant.
use super::*;
use std::collections::BTreeMap;

struct Part<'a> {
    scan: &'a Summary,
    prefix: String,
}
fn parts(rows: &[Summary]) -> BTreeMap<char, Part<'_>> {
    let mut out = BTreeMap::new();
    for scan in rows
        .iter()
        .filter(|s| s.available && matches!(s.status.as_str(), "complete" | "partial"))
    {
        for (n, item) in scan.ranges.iter().enumerate() {
            let (key, root) = if scan.ranges.len() == 1 {
                ("", item.as_str())
            } else {
                item.split_once(" · ").unwrap_or(("", item))
            };
            if root.len() != 3
                || !root.ends_with(":\\")
                || !root.as_bytes()[0].is_ascii_alphabetic()
            {
                continue;
            }
            let letter = (root.as_bytes()[0] as char).to_ascii_uppercase();
            let prefix = if scan.ranges.len() == 1 && key.is_empty() {
                String::new()
            } else if key == format!("{letter}盘-{}", n + 1) {
                format!("{key}\\")
            } else {
                continue;
            };
            out.entry(letter).or_insert(Part { scan, prefix });
        }
    }
    out
}
pub(super) fn retained(rows: &[Summary]) -> Vec<i64> {
    parts(rows).values().map(|p| p.scan.id).collect()
}

// Recommendations still need drive results after a folder-only scan.
fn drive_view(rows: &[Summary]) -> Option<(i64, BTreeMap<char, Part<'_>>)> {
    let all = parts(rows);
    let anchor = all.values().map(|p| p.scan.id).max()?;
    all.values().any(|p| p.scan.id != anchor).then_some((-anchor, all))
}

fn view(rows: &[Summary]) -> Option<(i64, BTreeMap<char, Part<'_>>)> {
    let latest = rows
        .iter()
        .find(|r| matches!(r.status.as_str(), "complete" | "partial"))?;
    let all = parts(rows);
    if !latest.available
        || latest.ranges.is_empty()
        || all.len() <= latest.ranges.len()
        || all.values().filter(|p| p.scan.id == latest.id).count() != latest.ranges.len()
    {
        return None;
    }
    Some((-latest.id, all))
}
fn labels(parts: &BTreeMap<char, Part<'_>>) -> Vec<String> {
    parts.keys().map(|d| format!("{d}盘 · {d}:\\")).collect()
}
pub(crate) fn ranges(dir: &Path, id: i64) -> Result<Vec<String>> {
    let rows = history(dir)?;
    if id < 0 {
        return drive_view(&rows)
            .filter(|(k, _)| *k == id)
            .map(|(_, m)| labels(&m))
            .ok_or_else(|| "expired view".into());
    }
    Ok(rows
        .into_iter()
        .find(|r| r.id == id)
        .ok_or("missing scan")?
        .ranges)
}
pub fn combined(dir: &Path, rows: &[Summary]) -> Result<Option<Summary>> {
    let Some((id, all)) = view(rows) else {
        return Ok(None);
    };
    let mut out = Summary {
        id,
        quick: true,
        available: true,
        status: "complete".into(),
        ranges: labels(&all),
        ..Default::default()
    };
    let mut seen = std::collections::HashSet::new();
    for part in all.values() {
        let s = part.scan;
        if !seen.insert(s.id) {
            continue;
        }
        out.started = out.started.max(s.started);
        out.errors += s.errors;
        out.excluded += s.excluded;
        out.links += s.links;
        out.offline += s.offline;
        if s.status == "partial" {
            out.status = s.status.clone()
        }
        if all.values().filter(|v| v.scan.id == s.id).count() == s.ranges.len() {
            out.files += s.files;
            out.bytes += s.bytes;
        } else {
            for v in all.values().filter(|v| v.scan.id == s.id) {
                let (n, b): (u64, u64) = snapshot(dir, s.id, true, |tx| {
                    Ok(tx.query_row("SELECT count(*),coalesce(sum(bytes),0) FROM entries WHERE run=? AND path>=? AND path<?",params![s.id,v.prefix,format!("{}]",v.prefix.trim_end_matches('\\'))],|r|Ok((r.get(0)?,r.get(1)?)))?)
                })?;
                out.files += n;
                out.bytes += b;
            }
        }
    }
    Ok(Some(out))
}

pub(crate) fn browse<T>(
    dir: &Path,
    id: i64,
    archive: bool,
    read: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T>,
) -> Result<T> {
    if id >= 0 {
        return snapshot(dir, id, archive, read);
    }
    let rows = history(dir)?;
    let (_, all) = drive_view(&rows)
        .filter(|(k, _)| *k == id)
        .ok_or("expired view")?;
    let db = inventory(dir)?;
    let tx = db.unchecked_transaction()?;
    let mut entries = Vec::new();
    let mut markers = Vec::new();
    for (letter, part) in all {
        let s = part.scan;
        tx.query_row(
            "SELECT 1 FROM checkpoint WHERE run=? AND files=? AND bytes=?",
            params![s.id, s.files, s.bytes],
            |_| Ok(()),
        )?;
        // Only validated drive letters, generated prefixes and integer ids enter SQL.
        let prefix = part.prefix;
        let start = prefix.chars().count() + 1;
        let run = s.id;
        let selection = |col: &str| {
            if prefix.is_empty() {
                String::new()
            } else {
                format!(
                    " AND {col}>='{prefix}' AND {col}<'{}]'",
                    prefix.trim_end_matches('\\')
                )
            }
        };
        entries.push(format!("SELECT {id} AS run,rowid AS rowid,'{letter}盘\\'||substr(path,{start}) AS path,bytes,allocated,category,NULL AS digest FROM main.entries WHERE run={run}{}",selection("path")));
        let root = prefix.trim_end_matches('\\');
        markers.push(format!("SELECT {id} AS run,CASE WHEN parent='{root}' THEN '{letter}盘' ELSE '{letter}盘\\'||substr(parent,{start}) END AS parent,name,kind FROM main.discovery_markers WHERE run={run} AND (parent='{root}' OR (1{}))",selection("parent")));
    }
    tx.execute_batch(&format!(
        "CREATE TEMP VIEW entries AS {}; CREATE TEMP VIEW discovery_markers AS {};",
        entries.join(" UNION ALL "),
        markers.join(" UNION ALL ")
    ))?;
    read(&tx)
}

#[test]
fn rescan_replaces_one_drive_and_keeps_real_history() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let c = control(dir)?;
    let db = inventory(dir)?;
    let add = |id: i64, ranges: Vec<&str>, items: Vec<(&str, u64)>| -> Result<()> {
        let bytes = items.iter().map(|i| i.1).sum::<u64>();
        let sealed =
            crate::coordinator::local_data(range_key(id), &serde_json::to_vec(&ranges)?, true)?;
        c.execute(
            "INSERT INTO scans(id,status,files,bytes) VALUES(?,'complete',?,?)",
            params![id, items.len(), bytes],
        )?;
        c.execute("INSERT INTO scan_ranges VALUES(?,?)", params![id, sealed])?;
        for (path, n) in &items {
            db.execute(
                "INSERT INTO entries VALUES(?,?,?,NULL,'other',NULL)",
                params![id, path, n],
            )?;
        }
        db.execute(
            "INSERT INTO checkpoint VALUES(?,?,?)",
            params![id, items.len(), bytes],
        )?;
        Ok(())
    };
    add(1, vec!["C:\\"], vec![("a", 3)])?;
    add(2, vec!["D:\\"], vec![("b", 5)])?;
    let merged = combined(dir, &history(dir)?)?.unwrap();
    assert_eq!((merged.files, merged.bytes), (2, 8));
    assert_eq!(
        space_query(dir, -2, "", "", false, 0, None, false)?.len(),
        2
    );
    assert_eq!(
        scoped_page(dir, -2, "a", 0, false, None, "")?[0].path,
        r"C盘\a"
    );
    assert!(published(dir, -2, |_| Ok(())).is_err());
    add(
        3,
        vec!["C盘-1 · C:\\", "D盘-2 · D:\\"],
        vec![(r"C盘-1\old", 11), (r"D盘-2\code\package.json", 7)],
    )?;
    assert!(combined(dir, &history(dir)?)?.is_none());
    add(4, vec!["C:\\"], vec![("new", 17)])?;
    c.execute(
        "INSERT INTO scans(id,status,files,bytes) VALUES(5,'cancelled',0,0)",
        [],
    )?;
    recover(dir)?;
    let merged = combined(dir, &history(dir)?)?.unwrap();
    assert_eq!((merged.id, merged.files, merged.bytes), (-4, 2, 24));
    assert_eq!(original(dir,-4,r"D盘\code\package.json")?,(3,r"D盘-2\code\package.json".to_owned()));
    assert_eq!(original(dir,-4,r"C盘\new")?,(4,"new".to_owned()));
    let mut scoped = history(dir)?;
    let mut folder = scoped.iter().find(|r| r.id == 4).unwrap().clone();
    folder.id = 6;
    folder.ranges = vec![r"C:\work".into()];
    scoped.insert(0, folder);
    assert!(view(&scoped).is_none());
    assert_eq!(drive_view(&scoped).unwrap().0, -4);
    for n in 6..65 {
        c.execute("INSERT INTO scans(id,status) VALUES(?,'cancelled')", [n])?;
    }
    recover(dir)?;
    assert_eq!(combined(dir, &history(dir)?)?.unwrap().bytes, 24);
    assert_eq!(
        space_query(dir, -4, "D盘", "", false, 0, None, false)?[0].name,
        "code"
    );
    assert_eq!(scoped_page(dir, -4, "", 0, false, None, "")?.len(), 2);
    assert!(scoped_page(dir, -4, "old", 0, false, None, "")?.is_empty());
    assert!(scoped_page(dir, -2, "", 0, false, None, "").is_err());
    assert!(!crate::discovery::catalog(dir, -4)?.groups.is_empty());
    assert!(crate::discovery::with_folder(dir, -4, r"C盘\..\Windows", true, |_| Ok(())).is_err());
    assert!(crate::discovery::with_folder(dir, -4, r"C盘\unknown", false, |_| Ok(())).is_err());
    Ok(())
}

// Translate one merged selection back to its indexed key for point/range lookups.
// This avoids re-enumerating all drives when opening a folder or asking the model.
pub(crate) fn original(dir: &Path, id: i64, path: &str) -> Result<(i64, String)> {
    if id >= 0 {
        return Ok((id, path.to_owned()));
    }
    let rows = history(dir)?;
    let (_, all) = view(&rows)
        .filter(|(k, _)| *k == id)
        .ok_or("expired view")?;
    let (label, tail) = path.split_once('\\').unwrap_or((path, ""));
    let letter = label.chars().next().ok_or("drive")?;
    if label != format!("{letter}盘") {
        return Err("unknown drive".into());
    }
    let part = all.get(&letter).ok_or("drive unavailable")?;
    Ok((
        part.scan.id,
        format!("{}{tail}", part.prefix)
            .trim_end_matches('\\')
            .to_owned(),
    ))
}
