//! Only derived state survives. Neither the file path nor transcript is saved.
use super::*;
use crate::Result as CoreResult;
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::io::Write;

pub(super) fn db(dir: &Path) -> CoreResult<Connection> {
    let c = crate::store::control(dir)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS meter_sessions(
        revision INTEGER PRIMARY KEY AUTOINCREMENT,session TEXT UNIQUE NOT NULL,
        locator TEXT NOT NULL, data BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS meter_file ON meter_sessions(locator,revision);",
    )?;
    Ok(c)
}

// Bind every DPAPI chunk to this session, position, length and compressed digest.
fn protect(id: &str, data: &[u8], seal: bool) -> CoreResult<Vec<u8>> {
    let chunks: Vec<Vec<u8>>;
    let (hash, parts) = if seal {
        (
            Sha256::digest(data).to_vec(),
            data.chunks(96000).collect::<Vec<_>>(),
        )
    } else {
        let (hash, blocks): (Vec<u8>, Vec<Vec<u8>>) = serde_json::from_slice(data)?;
        chunks = blocks;
        (hash, chunks.iter().map(Vec::as_slice).collect())
    };
    let mut result = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let entropy = Sha256::digest(serde_json::to_vec(&(
            "local-meter-v1",
            id,
            &hash,
            i,
            parts.len(),
        ))?);
        result.push(crate::coordinator::local_data(entropy.into(), p, seal)?);
    }
    if seal {
        return Ok(serde_json::to_vec(&(hash, result))?);
    }
    let bytes = result.concat();
    if Sha256::digest(&bytes)[..] != hash {
        return Err("invalid snapshot".into());
    }
    Ok(bytes)
}
pub(super) fn get(c: &Connection, id: &str) -> CoreResult<Option<Value>> {
    let record=c.query_row("SELECT session,revision,data,locator FROM meter_sessions WHERE session=?1 OR ?1='' ORDER BY revision DESC LIMIT 1",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,Vec<u8>>(2)?,r.get::<_,String>(3)?))).optional()?;
    let Some((id, v, b, loc)) = record else {
        return Ok(None);
    };
    let bytes = protect(&id, &b, false)?;
    let mut s: Value = serde_json::from_reader(ZlibDecoder::new(bytes.as_slice()))?;
    if s["session"] != id {
        return Err("inconsistent session".into());
    }
    s["version"] = v.into();
    s["_locator"] = loc.into();
    Ok(Some(s))
}
pub(super) fn write(c: &mut Connection, s: &mut Value, expected: i64) -> CoreResult<()> {
    let id = s["session"].as_str().ok_or("missing id")?;
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(&serde_json::to_vec(s)?)?;
    let sealed = protect(id, &z.finish()?, true)?;
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let removed = tx.execute(
        "DELETE FROM meter_sessions WHERE session=? AND revision=?",
        params![id, expected],
    )?;
    if expected != 0 && removed != 1 {
        return Err("stale".into());
    }
    tx.execute(
        "INSERT INTO meter_sessions(session,locator,data) VALUES(?,?,?)",
        params![id, s["_locator"].as_str().ok_or("locator")?, sealed],
    )?;
    let version = tx.last_insert_rowid();
    tx.commit()?;
    s["version"] = version.into();
    Ok(())
}
pub(super) fn previous(c: &Connection, loc: &str) -> CoreResult<Option<Value>> {
    let id = c
        .query_row(
            "SELECT session FROM meter_sessions WHERE locator=? ORDER BY revision DESC LIMIT 1",
            [loc],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    if let Some(id) = id {
        get(c, &id)
    } else {
        Ok(None)
    }
}
pub(super) fn list(c: &Connection) -> CoreResult<Value> {
    let mut stmt = c.prepare("SELECT session FROM meter_sessions ORDER BY revision DESC")?;
    let mut list = vec![];
    for id in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let Some(s) = get(c, &id?)? else { continue };
        let rows = s["rows"].as_array().ok_or("invalid rows")?;
        let last = rows.last().unwrap_or(&Value::Null);
        list.push(json!({"session":s["session"],"at":last["at"],"model":last["model"],"total":sum(rows,"total")}));
    }
    Ok(Value::Array(list))
}
