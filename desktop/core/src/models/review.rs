//! Model review uses only the published index and explicitly supplied text.
//! No path provided by the renderer is opened or resolved.
use super::{
    catalog::{Catalog, Suggestion},
    graph,
};
use crate::{
    Result,
    coordinator::local_data,
    store::{control, published},
};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;
fn db(dir: &Path) -> Result<rusqlite::Connection> {
    let conn = control(dir)?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS model_notes(identity BLOB NOT NULL PRIMARY KEY,sealed BLOB NOT NULL);
 CREATE TABLE IF NOT EXISTS model_cards(id INTEGER PRIMARY KEY CHECK(id=1),sealed BLOB NOT NULL);")?;
    Ok(conn)
}
fn card_key() -> [u8; 32] {
    Sha256::digest(b"witchup.model.catalog.1").into()
}
pub fn import(dir: &Path, input: &str, confirm: impl FnOnce(usize) -> bool) -> Result<bool> {
    if input.len() > 120000 {
        return Err("catalog too large".into());
    }
    let mut cards = Catalog::default();
    cards.replace(input.as_bytes())?;
    if !confirm(cards.len()) {
        return Ok(false);
    }
    let bytes = local_data(card_key(), input.as_bytes(), true)?;
    db(dir)?.execute("INSERT OR REPLACE INTO model_cards VALUES(1,?)", [bytes])?;
    Ok(true)
}
fn read_catalog(dir: &Path) -> Result<Catalog> {
    let mut catalog = Catalog::default();
    if let Some(data) = db(dir)?
        .query_row("SELECT sealed FROM model_cards WHERE id=1", [], |r| {
            r.get::<_, Vec<u8>>(0)
        })
        .optional()?
    {
        catalog.replace(&local_data(card_key(), &data, false)?)?;
    }
    Ok(catalog)
}
fn model(dir: &Path, id: i64, entry: i64) -> Result<(String, [u8; 32])> {
    published(dir, id, |tx| {
        let (name,stamp):(String,[u8;32])=tx.query_row("SELECT path,stamp FROM entries e JOIN locations l ON l.run=e.run AND l.entry=e.rowid WHERE e.run=? AND e.rowid=? AND e.category='model'",params![id,entry],|r|Ok((r.get(0)?,r.get(1)?)))?;
        Ok((
            name,
            Sha256::new()
                .chain_update(b"witchup.model.note.1")
                .chain_update(stamp)
                .finalize()
                .into(),
        ))
    })
}
#[derive(Serialize)]
pub struct Detail {
    pub note: Option<String>,
    pub candidate: Option<Suggestion>,
    pub precision: Option<String>,
}
pub fn detail(dir: &Path, id: i64, entry: i64) -> Result<Detail> {
    let (name, key) = model(dir, id, entry)?;
    let leaf = Path::new(&name)
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("invalid path")?;
    let cards = read_catalog(dir)?;
    let evidence = cards.evaluate(leaf, None)?;
    let data: Option<Vec<u8>> = db(dir)?
        .query_row(
            "SELECT sealed FROM model_notes WHERE identity=?",
            [key],
            |r| r.get(0),
        )
        .optional()?;
    let note = match data {
        Some(bytes) => Some(String::from_utf8(local_data(key, &bytes, false)?)?),
        None => None,
    };
    Ok(Detail {
        note,
        candidate: evidence.filename_candidate.cloned(),
        precision: evidence.name_precision,
    })
}
pub fn benchmark(
    dir: &Path,
    id: i64,
    entry: i64,
    input: &str,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<bool> {
    let text = input.trim();
    if text.len() > 4096 || text.contains('\0') {
        return Err("invalid measurement".into());
    }
    let (name, key) = model(dir, id, entry)?;
    if !confirm(&name) {
        return Ok(false);
    }
    if model(dir, id, entry)?.1 != key {
        return Err("changed".into());
    }
    let db = db(dir)?;
    if text.is_empty() {
        db.execute("DELETE FROM model_notes WHERE identity=?", [key])?;
    } else {
        let bytes = local_data(key, text.as_bytes(), true)?;
        db.execute(
            "INSERT OR REPLACE INTO model_notes VALUES(?,?)",
            params![key, bytes],
        )?;
    }
    Ok(true)
}
#[derive(Serialize)]
pub struct Link {
    pub graph: usize,
    pub node: u64,
    pub matches: Vec<String>,
    pub downstream: Vec<u64>,
}
pub fn analyze(dir: &Path, id: i64, input: &str) -> Result<Vec<Link>> {
    if input.len() > 1024 * 1024 {
        return Err("workflow too large".into());
    }
    let paths: Vec<String> = published(dir, id, |tx| {
        let mut query=tx.prepare("SELECT path FROM entries WHERE run=? AND category IN ('model','model_disabled') ORDER BY path LIMIT 32769")?;
        let mut total = 0;
        let mut rows = Vec::new();
        for row in query.query_map([id], |r| r.get::<_, String>(0))? {
            let path = row?;
            total += path.len();
            if total > 8 * 1024 * 1024 {
                return Err("index too large".into());
            }
            rows.push(path)
        }
        Ok(rows)
    })?;
    let refs: Vec<_> = paths.iter().map(String::as_str).collect();
    let deps = graph::dependencies(input.as_bytes(), &refs).map_err(|_| "invalid workflow")?;
    let mut total = 0;
    let mut reply = Vec::new();
    for d in deps {
        total += d.downstream.len() * 20 + 64;
        let mut matches = Vec::new();
        for n in d.candidates {
            total += paths[n].len();
            if total > 512 * 1024 {
                return Err("ambiguous workflow too large".into());
            }
            matches.push(paths[n].clone());
        }
        if total > 512 * 1024 || reply.len() >= 1024 {
            return Err("too many nodes".into());
        }
        reply.push(Link {
            graph: d.graph,
            node: d.node,
            matches,
            downstream: d.downstream,
        });
    }
    Ok(reply)
}
