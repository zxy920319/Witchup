//! Only explicitly selected Skills roots get an inventory. Listing candidates
//! checks the directory itself, never enumerates an Agent home.
use super::*;
use crate::discovery::{Catalog, Group};

const HOMES: &[(&str, &str)] = &[
    (".agents", "全局 Skills"),
    (".codex", "Codex Skills"),
    (".claude", "Claude Skills"),
    (".cursor", "Cursor Skills"),
    (".gemini", "Gemini Skills"),
    (r".config\opencode", "OpenCode Skills"),
    (".dsh", "DSH Skills"),
];

fn normalize(path: &Path) -> PathBuf {
    let path = path.to_string_lossy();
    PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(&path).to_lowercase())
}

fn exact(profile: &Path, path: &Path) -> bool {
    let path = normalize(path);
    HOMES
        .iter()
        .any(|(name, _)| normalize(&profile.join(name).join("skills")) == path)
}

pub(super) fn allowed(path: &Path) -> bool {
    crate::tools::package::profile().is_ok_and(|base| exact(&base, path))
}

pub fn append(dir: &Path, catalog: &mut Catalog) {
    let Ok(base) = crate::tools::package::profile() else {
        return;
    };
    let Ok(blocked) = cleanup::exclusions(dir) else {
        return;
    };
    let mut candidates: Vec<_> = HOMES
        .iter()
        .map(|&(home, marker)| (base.join(home).join("skills"), marker))
        .collect();
    // Only propose existing indexed project collections, never arbitrary cache copies.
    let repos: std::collections::HashSet<_> = catalog
        .groups
        .iter()
        .filter(|g| g.marker == "Git 仓库")
        .map(|g| normalize(Path::new(&g.path)))
        .collect();
    let mut seen = std::collections::HashSet::new();
    for group in catalog.groups.iter().filter(|g| g.kind == "skills") {
        let Some(path) = Path::new(&group.path).parent() else {
            continue;
        };
        if !path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("skills"))
        {
            continue;
        }
        let Some(parent) = path.parent() else {
            continue;
        };
        let repo = if parent
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(".agents"))
        {
            parent.parent().unwrap_or(parent)
        } else {
            parent
        };
        if repos.contains(&normalize(repo)) && seen.insert(normalize(path)) {
            candidates.push((path.to_owned(), "项目 Skills"));
        }
    }
    for (path, marker) in candidates {
        let key = normalize(&path);
        if blocked
            .iter()
            .any(|p| key.starts_with(normalize(p)) || normalize(p).starts_with(&key))
            || local_directory(&path).is_err()
        {
            continue;
        }
        catalog.groups.push(Group {
            kind: "skill_roots",
            marker,
            path: path.display().to_string(),
            ..Group::default()
        });
    }
}

// Only the narrowly scoped folder picker and approved recommendation flow
// may request this metadata-only grant. Never enable hashing for a private root.
pub fn grant(dir: &Path, path: &Path, hash: bool) -> Result<Grant> {
    if path
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("skills"))
        && allowed(path)
    {
        if hash {
            return Err("skills inventory is metadata only".into());
        }
        let key = normalize(path);
        if cleanup::exclusions(dir)?
            .iter()
            .any(|p| key.starts_with(normalize(p)) || normalize(p).starts_with(&key))
        {
            return Err("excluded skills root".into());
        }
        Grant::local_checked(path, &[dir.to_owned()], false, true)
    } else {
        Grant::local(path, &[dir.to_owned()], hash)
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Total {
    pub position: usize,
    pub count: i64,
    pub bytes: i64,
    pub net: Option<i64>,
    pub delta: Option<i64>,
}

fn measure(db: &rusqlite::Connection, run: i64, prefix: &str) -> Result<(i64, i64)> {
    // Match exactly <skill>\SKILL.md, not nested examples or resources.
    let upper = format!("{prefix}{}", char::MAX);
    Ok(db.query_row(r"WITH selected AS (
        SELECT substr(path,length(?2)+1) AS tail,bytes FROM entries
        WHERE run=?1 AND path>=?2 AND path<?3
    ) SELECT count(DISTINCT CASE WHEN instr(tail,'\')>1 AND
        lower(substr(tail,instr(tail,'\')+1))='skill.md' THEN lower(substr(tail,1,instr(tail,'\')-1)) END),
        coalesce(sum(bytes),0) FROM selected",params![run,prefix,upper],|r|Ok((r.get(0)?,r.get(1)?)))?)
}

pub(super) fn totals(
    db: &rusqlite::Connection,
    idx: &rusqlite::Connection,
    grant: &Grant,
    summary: &Summary,
) -> Result<Vec<Total>> {
    let mut result = vec![];
    if summary.status != "complete" || grant.collection.is_some() || grant.minimum != 0 {
        return Ok(result);
    }
    for (position, g) in grant.roots().enumerate() {
        if !g
            .root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("skills"))
        {
            continue;
        }
        let (count, bytes) = measure(idx, summary.id, &g.prefix)?;
        let previous: Option<(i64, i64)> = db.query_row(
            "SELECT count,bytes FROM skill_totals WHERE scope=? AND run<? ORDER BY run DESC LIMIT 1",
            params![g.scope()?, summary.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;
        result.push(Total {
            position,
            count,
            bytes,
            net: previous.map(|p| count - p.0),
            delta: previous.map(|p| bytes - p.1),
        });
    }
    Ok(result)
}
pub(super) fn publish(db: &rusqlite::Connection, grant: &Grant, s: &Summary) -> Result<()> {
    for t in &s.skill_totals {
        let root = grant.roots().nth(t.position).ok_or("missing skills root")?;
        db.execute(
            "INSERT INTO skill_totals(run,position,scope,count,bytes,net,delta) VALUES(?,?,?,?,?,?,?)",
            params![s.id, t.position, root.scope()?, t.count, t.bytes, t.net, t.delta],
        )?;
    }
    Ok(())
}
pub(crate) fn history(db: &rusqlite::Connection, id: i64) -> rusqlite::Result<Vec<Total>> {
    let mut stmt = db.prepare(
        "SELECT position,count,bytes,net,delta FROM skill_totals WHERE run=? ORDER BY position",
    )?;
    stmt.query_map([id], |r| {
        Ok(Total {
            position: r.get(0)?,
            count: r.get(1)?,
            bytes: r.get(2)?,
            net: r.get(3)?,
            delta: r.get(4)?,
        })
    })?
    .collect()
}

#[test]
fn restrict_to_exact_skill_folders() {
    let home = Path::new(r"C:\Users\demo");
    assert!(exact(home, Path::new(r"\\?\C:\Users\demo\.codex\skills")));
    for p in [
        r".codex",
        r".codex\sessions",
        r".codex\skills\foo",
        r".codex\skills\..\auth",
        r".codex\plugins\cache\skills",
    ] {
        assert!(!exact(home, &home.join(p)));
    }
}

#[test]
fn compares_two_new_skills_without_counting_resources() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let path = root.path().join("skills");
    fs::create_dir(&path)?;
    let grant = Grant::local(&path, &[dir.path().to_owned()], false)?;
    let db = control(dir.path())?;
    let idx = inventory(dir.path())?;
    idx.execute_batch(
        r"INSERT INTO entries(run,path,bytes) VALUES
      (1,'one\SKILL.md',3),(2,'one\SKILL.md',3),(2,'two\skill.md',4),(2,'three\SKILL.md',6),
      (2,'two\examples\SKILL.md',10),(2,'two\icon.png',9),(2,'README.md',1),
      (3,'D盘-1\one\SKILL.md',3),(3,'D盘-2\two\SKILL.md',4);",
    )?;
    let mut s = Summary {
        id: 1,
        status: "complete".into(),
        ..Default::default()
    };
    s.skill_totals = totals(&db, &idx, &grant, &s)?;
    assert_eq!(s.skill_totals[0].net, None);
    publish(&db, &grant, &s)?;
    s.id = 2;
    s.skill_totals = totals(&db, &idx, &grant, &s)?;
    publish(&db, &grant, &s)?;
    let current = &history(&db, 2)?[0];
    assert_eq!(
        (current.count, current.net, current.delta),
        (3, Some(2), Some(30))
    );
    assert_eq!(measure(&idx, 3, "D盘-2\\")?, (1, 4));
    s.status = "partial".into();
    assert!(totals(&db, &idx, &grant, &s)?.is_empty());
    Ok(())
}
