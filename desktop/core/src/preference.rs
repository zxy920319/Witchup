//! File-level suppression. Preferences never grant cleanup rights.
use super::*;
fn period(choice: &str) -> Result<(&'static str, Option<i64>)> {
    Ok(match choice {
        "keep" => ("永久保留", None),
        "important" => ("重要资料", None),
        "mute" => ("不再推荐", None),
        "later30" => ("30 天后提醒", Some(30)),
        "later90" => ("90 天后提醒", Some(90)),
        _ => return Err("unknown preference".into()),
    })
}
pub fn prefer(
    dir: &Path,
    root: &Path,
    id: i64,
    entry: i64,
    choice: &str,
    confirm: impl FnOnce(&str, &Path) -> bool,
) -> Result<bool> {
    let (label, days) = period(choice)?;
    let grant = Grant::local(root, &[dir.to_owned()], false)?;
    if grant.scope()? != scope(dir, id)? {
        return Err("wrong root".into());
    }
    let (name, stamp): (String, [u8; 32]) = crate::store::published(dir, id, |tx| {
        Ok(tx.query_row("SELECT e.path,l.stamp FROM entries e JOIN locations l ON l.run=e.run AND l.entry=e.rowid WHERE e.run=? AND e.rowid=?",params![id,entry],|r|Ok((r.get(0)?,r.get(1)?)))?)
    })?;
    let path = relative_path(&grant, &name)?;
    let _pins = local_directory(path.parent().ok_or("parent")?)?;
    let f = open(&path, false)?;
    if location_stamp(&f, &name)? != stamp || links(&f)? != 1 {
        return Err("changed".into());
    }
    let object = format!("{id}-{entry}");
    if !confirm(label, &path) {
        cancelled(dir, object, "preference")?;
        return Ok(false);
    }
    audited(dir, object, "preference", || {
        grant.check_root()?;
        crate::store::published(dir, id, |_| Ok(()))?;
        if location_stamp(&f, &name)? != stamp {
            return Err("changed".into());
        }
        let path = path.to_str().ok_or("invalid path")?.to_lowercase();
        database(dir)?.execute("INSERT OR REPLACE INTO file_preferences(path,kind,identity,expires) VALUES(?,?,?,unixepoch()+?*86400)",params![path,choice,stamp,days])?;
        Ok(true)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries() -> Result<()> {
        let state = tempfile::tempdir()?;
        let c = database(state.path())?;
        for choice in ["keep", "important", "mute", "later30", "later90"] {
            let days = period(choice)?.1;
            c.execute("INSERT INTO file_preferences(path,kind,identity,expires) VALUES(?,?,zeroblob(32),unixepoch()+?*86400)",params![choice,choice,days])?;
        }
        assert!(period("allow").is_err());
        assert_eq!(rules(&c)?.len(), 5);
        c.execute("UPDATE file_preferences SET expires=expires-29*86400", [])?;
        assert_eq!(rules(&c)?.len(), 5);
        c.execute("UPDATE file_preferences SET expires=expires-86400", [])?;
        assert_eq!(rules(&c)?.len(), 4);
        c.execute("UPDATE file_preferences SET expires=expires-59*86400", [])?;
        assert_eq!(rules(&c)?.len(), 4);
        c.execute("UPDATE file_preferences SET expires=expires-86400", [])?;
        assert_eq!(rules(&c)?.len(), 3);
        drop(c);
        let saved = records(state.path())?.rules;
        assert_eq!(saved.len(), 5);
        assert_eq!(saved.iter().filter(|x| x.expires.is_some()).count(), 2);
        for r in saved {
            assert!(r.id < 0);
            remove(state.path(), r.id)?;
            assert!(remove(state.path(), r.id).is_err());
        }
        assert!(records(state.path())?.rules.is_empty());
        Ok(())
    }
}
