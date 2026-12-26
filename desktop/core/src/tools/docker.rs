//! Fixed local Docker CLI. Never inherit a context, user config or credentials.
use super::{package, process};
use crate::Result;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::{Duration, Instant},
};
const CLI: &str = r"C:\Program Files\Docker\Docker\resources\bin\docker.exe";
const PIN: &str = "4726a71db9216b18ca4b7608dfcd49b9ef403c2f1c15e6f576d4c4a2db2bac1e";
const LOCAL: &str = "npipe:////./pipe/docker_engine";
const DF: &[&str] = &[
    "system",
    "df",
    "--format",
    "{{.Type}}\t{{.TotalCount}}\t{{.Size}}\t{{.Reclaimable}}",
];

type Query<'a> = dyn Fn(&[&str]) -> Result<String> + 'a;

fn cli<T>(active: &dyn Fn() -> bool, use_client: impl FnOnce(&Query) -> Result<T>) -> Result<T> {
    let image = Path::new(CLI);
    let mut pins = package::Pins::default();
    let binary = pins.file(image, PIN)?;
    package::signed(image, &binary)?;
    let temp = tempfile::tempdir()?;
    let home = temp.path();
    let config = home.to_str().ok_or("invalid path")?;
    let mut env = process::environment(home)?;
    for (key, value) in [
        ("DOCKER_CONFIG", config),
        ("HOME", config),
        ("TMP", config),
        ("TEMP", config),
        ("DOCKER_CLI_HINTS", "false"),
        ("DOCKER_BUILDKIT", "0"),
    ] {
        env.insert(key.into(), value.into());
    }
    use_client(&|params| {
        let mut args = vec!["--host", LOCAL, "--config", config];
        args.extend_from_slice(params);
        let run = process::Run {
            single_process: true,
            image,
            args: &args,
            cwd: home,
            env: env.clone(),
            input: &[],
            timeout: Duration::from_secs(if params.starts_with(&["builder", "prune"]) {
                120
            } else {
                15
            }),
        };
        let out = run.execute(|_| Ok(()), active)?;
        if out.code != 0 || out.stdout.len() > 2 * 1024 * 1024 {
            return Err("local Docker unavailable".into());
        }
        Ok(String::from_utf8(out.stdout)?)
    })
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Item {
    kind: &'static str,
    id: String,
    name: String,
    size: String,
    state: String,
    eligible: bool,
    pub protected: bool,
    #[serde(skip)]
    stamp: Option<String>,
}
pub struct Maintenance {
    pub status: &'static str,
    pub before: Vec<[String; 4]>,
    pub after: Option<Inventory>,
}
#[derive(Serialize)]
pub struct Inventory {
    pub rows: Vec<Item>,
    pub totals: Vec<[String; 4]>,
    #[serde(skip)]
    engine: String,
    #[serde(skip)]
    at: Instant,
}
fn engine(q: &Query) -> Result<String> {
    let id = q(&["info", "--format", "{{.ID}}"])?.trim().to_owned();
    if id.len() < 8 || !safe(&id) {
        return Err("unknown engine".into());
    }
    Ok(id)
}
fn safe(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
}
fn fields(s: &str) -> Result<[String; 4]> {
    let cells = s.split('\t').map(str::to_owned).collect::<Vec<_>>();
    if cells
        .iter()
        .any(|c| c.len() > 512 || c.contains(char::is_control))
    {
        return Err("bad fields".into());
    }
    cells.try_into().map_err(|_| "invalid table".into())
}
fn inspect(q: &Query) -> Result<Inventory> {
    let at = Instant::now();
    let server = engine(q)?;
    let mut rows = Vec::new();
    for (kind, args) in [
        (
            "container",
            &[
                "ps",
                "-a",
                "--no-trunc",
                "-s",
                "--format",
                "{{.ID}}\t{{.Names}}\t{{.Size}}\t{{.State}}",
            ][..],
        ),
        (
            "image",
            &[
                "image",
                "ls",
                "--no-trunc",
                "--format",
                "{{.ID}}\t{{.Repository}}:{{.Tag}}\t{{.Size}}\t-",
            ][..],
        ),
        (
            "volume",
            &[
                "volume",
                "ls",
                "--format",
                "{{.Name}}\t{{.Name}}\t-\t{{.Driver}}",
            ][..],
        ),
    ] {
        for line in q(args)?.lines() {
            if rows.len() >= 4096 {
                return Err("too many resources".into());
            }
            let [id, name, size, state] = fields(line)?;
            let hash = id.strip_prefix("sha256:").unwrap_or(&id);
            let stamp = if kind == "volume" && state == "local" && safe(&id) && rows.len() < 128 {
                volume(q, &id).ok()
            } else {
                None
            };
            let eligible = safe(&id)
                && match kind {
                    "volume" => stamp.is_some(),
                    "image" => {
                        hash.len() == 64
                            && hash.bytes().all(|x| x.is_ascii_hexdigit())
                            && q(&["ps", "-aq", "--filter", &format!("ancestor={id}")])
                                .is_ok_and(|s| s.trim().is_empty())
                    }
                    _ => {
                        hash.len() == 64
                            && hash.bytes().all(|x| x.is_ascii_hexdigit())
                            && (kind == "image"
                                || matches!(state.as_str(), "exited" | "created" | "dead"))
                    }
                };
            rows.push(Item {
                kind,
                id,
                name,
                size,
                state,
                eligible,
                protected: false,
                stamp,
            })
        }
    }
    let totals = q(DF)?.lines().map(fields).collect::<Result<Vec<_>>>()?;
    if totals.is_empty() || totals.len() > 32 || engine(q)? != server {
        return Err("incomplete inventory".into());
    }
    Ok(Inventory {
        rows,
        totals,
        engine: server,
        at,
    })
}
pub fn inventory(active: impl Fn() -> bool) -> Result<Inventory> {
    cli(&active, inspect)
}
fn volume(q: &Query, id: &str) -> Result<String> {
    if !q(&["ps", "-aq", "--filter", &format!("volume={id}")])?
        .trim()
        .is_empty()
    {
        return Err("referenced".into());
    }
    let created = q(&["volume", "inspect", "--format", "{{.CreatedAt}}", id])?;
    if !created.trim().starts_with("20") || created.len() > 80 {
        return Err("missing volume identity".into());
    }
    Ok(created)
}
fn preferences(dir: &Path) -> Result<rusqlite::Connection> {
    let c = rusqlite::Connection::open(dir.join("wumode.db"))?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS docker_protection(resource BLOB PRIMARY KEY, locked INTEGER NOT NULL)")?;
    Ok(c)
}
fn resource(engine: &str, r: &Item) -> [u8; 32] {
    Sha256::digest(format!("{}\\0{}\\0{}", engine, r.kind, r.id)).into()
}
impl Inventory {
    pub fn load_protection(&mut self, dir: &Path) -> Result<()> {
        use rusqlite::OptionalExtension;
        let c = preferences(dir)?;
        let mut query = c.prepare("SELECT locked FROM docker_protection WHERE resource=?")?;
        for r in &mut self.rows {
            r.protected = query
                .query_row([resource(&self.engine, r)], |row| row.get::<_, bool>(0))
                .optional()?
                .unwrap_or(r.kind == "container");
        }
        Ok(())
    }
    pub fn protect(
        &self,
        dir: &Path,
        index: usize,
        locked: bool,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<&'static str> {
        let r = self.rows.get(index).ok_or("missing")?;
        if self.at.elapsed().as_secs() >= 120 {
            return Err("expired".into());
        }
        if !confirm(&format!(
            "{} {} 的保护设置？对象 {}。此操作不移除任何资源。",
            if locked { "开启" } else { "解除" },
            r.kind,
            r.name
        )) {
            return Ok("cancelled");
        }
        preferences(dir)?.execute(
            "INSERT OR REPLACE INTO docker_protection VALUES(?,?)",
            rusqlite::params![resource(&self.engine, r), locked],
        )?;
        Ok("updated")
    }
    pub fn quick_image(&self, index: usize) -> bool {
        self.rows.get(index).is_some_and(|r| {
            r.kind == "image"
                && r.eligible
                && !r.protected
                && self
                    .rows
                    .iter()
                    .filter(|x| x.kind == "image" && x.id == r.id)
                    .count()
                    == 1
        })
    }
    pub fn prune(
        &self,
        dir: &Path,
        days: u16,
        active: impl Fn() -> bool,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<&'static str> {
        self.maintain(dir, None, days, active, confirm)
            .map(|r| r.status)
    }
    pub fn apply(
        &self,
        dir: &Path,
        index: Option<usize>,
        active: impl Fn() -> bool,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<&'static str> {
        self.maintain(dir, index, 30, active, confirm)
            .map(|r| r.status)
    }
    pub fn maintain(
        &self,
        dir: &Path,
        index: Option<usize>,
        days: u16,
        active: impl Fn() -> bool,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<Maintenance> {
        if !matches!(days, 1 | 3 | 7 | 30 | 90 | 180) {
            return Err("invalid age".into());
        }
        cli(&active, |q| {
            self.perform(q, dir, index, days, &active, confirm)
        })
    }
    fn perform(
        &self,
        q: &Query,
        dir: &Path,
        index: Option<usize>,
        days: u16,
        active: &dyn Fn() -> bool,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<Maintenance> {
        let valid = || active() && self.at.elapsed().as_secs() < 120;
        if !valid() || engine(q)? != self.engine {
            return Err("expired".into());
        }
        let row = index
            .map(|i| {
                self.rows
                    .get(i)
                    .filter(|r| r.eligible && !r.protected)
                    .ok_or("protected")
            })
            .transpose()?;
        let volume_id = || match row {
            Some(r) if r.kind == "volume" => volume(q, &r.id).map(Some),
            _ => Ok(None),
        };
        let stamp = volume_id()?;
        if row.and_then(|r| r.stamp.as_ref()) != stamp.as_ref() {
            return Err("replaced volume".into());
        }
        let age = format!("until={}h", days * 24);
        let (label, args) = match row {
            Some(r) => (
                format!(
                    "永久移除本机 Docker {} {}？\n{}\n数据可能无法恢复。不强制删除。",
                    r.kind, r.name, r.id
                ),
                vec![r.kind, "rm", r.id.as_str()],
            ),
            None => (
                format!(
                    "永久清除本机 Docker 超过 {days} 天未使用的可回收构建缓存？不清理卷、容器或镜像。"
                ),
                vec!["builder", "prune", "--filter", &age, "--force"],
            ),
        };
        if !valid() || !confirm(&label) || !valid() {
            return Ok(Maintenance {
                status: "cancelled",
                before: vec![],
                after: None,
            });
        }
        let mut fresh = inspect(q)?;
        fresh.load_protection(dir)?;
        if fresh.engine != self.engine || volume_id()? != stamp {
            return Err("identity changed".into());
        }
        if let Some(r) = row {
            let same = |list: &[Item]| {
                list.iter()
                    .filter(|x| x.kind == r.kind && x.id == r.id)
                    .count()
                    == 1
                    && list.contains(r)
            };
            if !same(&fresh.rows) || !same(&self.rows) {
                return Err("changed or ambiguous".into());
            }
        } else if self.totals != fresh.totals {
            return Err("usage changed".into());
        }
        let db = rusqlite::Connection::open(dir.join("wumode.db"))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS docker_actions(at INTEGER NOT NULL,kind TEXT NOT NULL,object BLOB NOT NULL,status TEXT NOT NULL)")?;
        db.execute(
            "INSERT INTO docker_actions VALUES(unixepoch(),?,?,'unconfirmed')",
            rusqlite::params![
                row.map_or("cache", |x| x.kind),
                Sha256::digest(format!("{}{}", self.engine, label)).as_slice()
            ],
        )?;
        let key = db.last_insert_rowid();
        if !valid() || engine(q)? != self.engine || volume_id()? != stamp || !valid() {
            return Err("expired".into());
        }
        let _ = q(&args)?;
        let after = inspect(q)?;
        let status = if after.engine != self.engine {
            "unconfirmed"
        } else if let Some(r) = row {
            if after.rows.iter().any(|a| a.kind == r.kind && a.id == r.id) {
                "unconfirmed"
            } else {
                "removed"
            }
        } else {
            let volumes = |list: &[Item]| {
                list.iter()
                    .filter(|x| x.kind == "volume")
                    .map(|x| &x.id)
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>()
            };
            if volumes(&after.rows) != volumes(&fresh.rows) {
                "unconfirmed"
            } else {
                "pruned"
            }
        };
        db.execute(
            "UPDATE docker_actions SET status=? WHERE rowid=?",
            rusqlite::params![status, key],
        )?;
        let verified = matches!(status, "removed" | "pruned");
        Ok(Maintenance {
            status,
            before: fresh.totals,
            after: verified.then_some(after),
        })
    }
}
#[cfg(test)]
mod tests;

fn overlaps(root:&Path,source:&str)->Result<bool>{
    let windows=source.replace('\\',"/").to_lowercase();
    let mut src=windows.as_str();
    for prefix in ["/run/desktop/mnt/host/","/host_mnt/","/mnt/"] {
        if let Some(tail)=src.strip_prefix(prefix){src=tail;break;}
    }
    let mapped=if src.as_bytes().get(1)==Some(&b'/') && src.as_bytes()[0].is_ascii_alphabetic(){
        format!("{}:/{}",&src[..1],&src[2..])
    }else{src.to_owned()};
    let path=Path::new(&mapped);
    if !path.is_absolute() || path.components().any(|c|matches!(c,std::path::Component::ParentDir)){return Err("unresolved bind mount".into());}
    let normalized=root.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase();
    Ok(path.starts_with(&normalized)||Path::new(&normalized).starts_with(path))
}
// Read mounts only through the pinned local CLI. Never expose mount sources
// outside the requested set, or count container PIDs as host processes.
pub(crate) fn project_bindings(
    roots: &[std::path::PathBuf],
    live: &dyn Fn() -> bool,
) -> Result<Vec<(String, Vec<usize>)>> {
    if !Path::new(CLI).try_exists()? {
        return Ok(vec![]);
    }
    cli(live, |q| {
        let ids = || q(&["ps", "--no-trunc", "--format", "{{.ID}}"]);
        let before = ids()?;
        let mut result = vec![];
        for id in before.lines() {
            if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("unknown container".into());
            }
            let raw = q(&["container", "inspect", "--format", "{{json .Mounts}}", id])?;
            let mounts: Vec<serde_json::Value> = serde_json::from_str(raw.trim())?;
            let mut owners = std::collections::BTreeSet::new();
            for mount in mounts.iter().filter(|v| v["Type"] == "bind") {
                let source = mount["Source"].as_str().ok_or("mount source")?;
                for (i, p) in roots.iter().enumerate() {
                    if overlaps(p, source)? {
                        owners.insert(i);
                    }
                }
            }
            if !owners.is_empty() {
                result.push((id.to_owned(), owners.into_iter().collect()));
            }
        }
        if ids()? != before {
            return Err("containers changed".into());
        }
        Ok(result)
    })
}

pub(crate) fn checkout_mounted(root:&Path,live:&dyn Fn()->bool)->Result<bool>{
    if !Path::new(CLI).try_exists()? {return Ok(false);}
    cli(live,|q|{
        let ids=||q(&["ps","--no-trunc","--format","{{.ID}}"]);
        let before=ids()?;
        for id in before.lines(){
            if id.len()!=64 || !id.bytes().all(|c|c.is_ascii_hexdigit()){return Err("unknown container".into());}
            let raw=q(&["container","inspect","--format","{{json .Mounts}}",id])?;
            let mounts:Vec<serde_json::Value>=serde_json::from_str(raw.trim())?;
            for m in mounts {
                if m["Type"].as_str().ok_or("mount type")?=="bind" && overlaps(root,m["Source"].as_str().ok_or("mount source")?)? {return Ok(true);}
            }
        }
        if ids()?!=before{return Err("containers changed".into());}
        Ok(false)
    })
}
#[test]
fn desktop_mounts_match_checkout_and_ancestors(){
    let root=Path::new(r"\\?\D:\Projects\One");
    for path in ["/run/desktop/mnt/host/d/projects","/host_mnt/d/projects/one/data",r"D:\projects\One"]{assert!(overlaps(root,path).unwrap());}
    assert!(!overlaps(root,r"D:\Projects\OneTwo").unwrap());
}

#[test]
#[ignore="explicit Docker fixture"]
fn live_checkout_mount()->Result<()>{
    let root=crate::names::env_var("WUMODE_TEST_MOUNT", "WITCHUP_TEST_MOUNT")?;
    assert!(checkout_mounted(Path::new(&root),&||true)?);
    Ok(())
}
