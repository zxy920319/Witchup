//! Explicit operations on one independently managed weight. This does not
//! authorize generic cleanup of protected model files or repository components.
use super::*;
#[path = "weight_recovery.rs"]
pub mod recovery;
const SUFFIX: &str = ".wumode-vault-disabled";
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Register { source: String },
    Hold { workflow: String },
    Disable { workflow: String },
    Enable,
}
fn source_ok(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://huggingface.co/") else {
        return false;
    };
    let parts: Vec<_> = rest.split('/').collect();
    url.len() <= 1024
        && parts.len() >= 5
        && parts[2] == "resolve"
        && parts.iter().all(|s| {
            !s.is_empty()
                && *s != "."
                && !s.contains("..")
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                && !s.to_ascii_lowercase().starts_with("hf_")
                && !matches!(
                    s.to_ascii_lowercase().as_str(),
                    "unet"
                        | "vae"
                        | "text_encoder"
                        | "transformer"
                        | "tokenizer"
                        | ".cache"
                        | "snapshots"
                        | "blobs"
                )
        })
        && supported(parts.last().unwrap())
}
fn supported(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    [".safetensors", ".gguf", ".onnx"]
        .iter()
        .any(|ext| lower.ends_with(ext))
        && !lower.contains("-of-")
        && !lower.starts_with("diffusion_pytorch_model")
        && !lower.starts_with("pytorch_model")
}
fn standalone(path: &Path) -> Result<()> {
    if path.components().any(|v| {
        matches!(
            v.as_os_str()
                .to_string_lossy()
                .to_ascii_lowercase()
                .as_str(),
            ".cache" | ".ollama" | "unet" | "text_encoder" | "vae" | "transformer" | "tokenizer"
        )
    }) {
        return Err("managed model".into());
    }
    for ancestor in path.ancestors().skip(1) {
        for marker in [
            ".git",
            ".gitattributes",
            "model_index.json",
            "config.json",
            "refs",
            "snapshots",
        ] {
            if !matches!(fs::symlink_metadata(ancestor.join(marker)),Err(e) if e.kind()==io::ErrorKind::NotFound)
            {
                return Err("repository or unknown".into());
            }
        }
    }
    Ok(())
}

fn proof(dir: &Path, run: i64, entry: i64) -> Result<Candidate> {
    if !control(dir)?.query_row(
        "SELECT status='complete' AND errors=0 AND offline=0 AND links=0 FROM scans WHERE id=?",
        [run],
        |r| r.get::<_, bool>(0),
    )? {
        return Err("incomplete".into());
    }
    crate::store::published(dir, run, |tx| {
        Ok(tx.query_row("SELECT e.path,e.bytes,l.stamp,e.digest,e.allocated FROM entries e JOIN locations l ON e.run=l.run AND e.rowid=l.entry WHERE e.run=? AND e.rowid=? AND e.category IN ('model','model_disabled') AND e.bytes>0",params![run,entry],|r|Ok(Candidate{created_seconds:None,idle_seconds:None,entry,relative:r.get(0)?,bytes:r.get(1)?,stamp:r.get(2)?,digest:r.get(3)?,allocated:r.get(4)?,kind:"weight"}))?)
    })
}
// The pasted workflow must be byte-identical to the sole workflow in
// this flat dedicated directory. Only the isolated Worker reads the file.
fn workflow_pin(root: &Path, weight: &str, input: &str, image: &Image) -> Result<File> {
    if input.is_empty() || input.len() > 1024 * 1024 {
        return Err("workflow required".into());
    }
    let graph = crate::models::graph::dependencies(input.as_bytes(), &[weight])
        .map_err(|_| "invalid workflow")?;
    let doc: serde_json::Value = serde_json::from_str(input)?;
    if !doc.as_object().is_some_and(|o| {
        !o.is_empty()
            && o.iter().all(|(k, n)| {
                k.parse::<u64>().is_ok() && n["class_type"].is_string() && n["inputs"].is_object()
            })
    }) || graph.iter().any(|d| !d.candidates.is_empty())
        || doc
            .to_string()
            .to_lowercase()
            .contains(&weight.to_lowercase())
    {
        return Err("unsupported or referenced".into());
    }
    let mut pin = None;
    for child in fs::read_dir(root)? {
        let child = child?;
        let name = child.file_name().into_string().map_err(|_| "unsafe name")?;
        if name == weight {
            continue;
        }
        if pin.is_some() || private(&name) || !name.ends_with(".json") {
            return Err("unknown companion".into());
        }
        let f = open(&child.path(), false)?;
        if links(&f)? != 1 || f.metadata()?.len() != input.len() as u64 {
            return Err("unmatched workflow".into());
        }
        let mut worker = Worker::spawn(&image.path, image.digest, |_| Ok(()))?;
        let actual = worker.inspect(
            Request {
                job: 1,
                sequence: 1,
                hash: true,
            },
            &f,
            || true,
        )?;
        if actual.digest != Some(Sha256::digest(input.as_bytes()).into()) {
            return Err("unmatched workflow".into());
        }
        pin = Some(f)
    }
    pin.ok_or_else(|| "workflow required".into())
}
pub struct Target<'a> {
    pub dir: &'a Path,
    pub root: &'a Path,
    pub image: &'a Image,
    pub run: i64,
    pub entry: i64,
}
impl Target<'_> {
    pub fn apply(
        &self,
        action: Action,
        confirm: impl FnOnce(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<bool> {
        let Self {
            dir,
            root,
            image,
            run,
            entry,
        } = *self;
        if !live() {
            return Err("inactive".into());
        }
        let grant = Grant::local(root, &[dir.to_owned()], true)?;
        if grant.scope()? != scope(dir, run)? {
            return Err("wrong root".into());
        }
        let row = proof(dir, run, entry)?;
        let name = &row.relative;
        let base = crate::names::strip_vault_disabled(name)
            .or_else(|| name.strip_suffix(".disksense-disabled"));
        if name.contains('\\')
            || base.is_some() != matches!(action, Action::Enable)
            || !supported(base.unwrap_or(name))
        {
            return Err("unsupported weight".into());
        }
        let path = relative_path(&grant, name)?;
        standalone(&path)?;
        let identity = Sha256::new()
            .chain_update(b"weight-v1")
            .chain_update(row.stamp)
            .chain_update(row.digest)
            .finalize();
        let c = database(dir)?;
        c.execute_batch("CREATE TABLE IF NOT EXISTS weight_sources(identity BLOB NOT NULL PRIMARY KEY,sealed BLOB NOT NULL)")?;
        let mut registration = None;
        let label = match &action {
            Action::Register { source } => {
                if !source_ok(source) {
                    return Err("not public".into());
                }
                format!("登记公开来源并复核完整摘要？不会访问链接。\n{source}")
            }
            Action::Disable { .. } => "停用并添加停用后缀？".into(),
            Action::Enable => "恢复原文件名？同名文件不会覆盖。".into(),
            Action::Hold { .. } => {
                let sealed: Vec<u8> = c.query_row(
                    "SELECT sealed FROM weight_sources WHERE identity=?",
                    [identity.as_slice()],
                    |r| r.get(0),
                )?;
                let source = String::from_utf8(crate::coordinator::local_data(
                    identity.into(),
                    &sealed,
                    false,
                )?)?;
                if !source_ok(&source) {
                    return Err("invalid registration".into());
                }
                registration = Some(source.clone());
                format!("隔离该模型？可从隔离区恢复，不释放空间。\n已登记 {source}")
            }
        };
        let operation = match action {
            Action::Register { .. } => "weight_register",
            Action::Enable => "weight_enable",
            Action::Disable { .. } => "weight_disable",
            Action::Hold { .. } => "weight_hold",
        };
        let object = format!("{run}-{entry}");
        if !confirm(&format!(
            "{label}\n{}\n只核对所选目录，外部脚本和工作流未检查。请确认这是独立权重且没有其他引用。",
            path.display()
        )) || !live()
        {
            cancelled(dir, object, operation)?;
            return Ok(false);
        }
        tracked(dir, object, operation, |op| {
            let pins = local_directory(&grant.root)?;
            crate::coordinator::Ledger::require_idle(dir, &pins)?;
            crate::file_checks::single_stream(&path)?;
            let f = verified(image, &path, name, row.stamp, row.digest)?;
            let _workflow = match &action {
                Action::Disable { workflow } | Action::Hold { workflow } => {
                    Some(workflow_pin(&grant.root, name, workflow, image)?)
                }
                _ => None,
            };
            grant.check_root()?;
            standalone(&path)?;
            if proof(dir, run, entry)?.stamp != row.stamp
                || exclusions(dir)?
                    .iter()
                    .any(|p| Path::new(&path.to_string_lossy().to_lowercase()).starts_with(p))
                || !live()
            {
                return Err("changed".into());
            }
            match action {
                Action::Register { source } => {
                    let bytes =
                        crate::coordinator::local_data(identity.into(), source.as_bytes(), true)?;
                    c.execute(
                        "INSERT OR REPLACE INTO weight_sources VALUES(?,?)",
                        params![identity.as_slice(), bytes],
                    )?;
                }
                Action::Hold { .. } => {
                    let held = isolate(&grant, &c, &grant.root, &f, &row, op)?;
                    recovery::record(&c, held, registration.as_deref().ok_or("missing source")?)?;
                }
                Action::Disable { .. } | Action::Enable => {
                    let next = base
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("{name}{SUFFIX}"));
                    let dst = relative_path(&grant, &next)?;
                    if exclusions(dir)?
                        .iter()
                        .any(|p| Path::new(&dst.to_string_lossy().to_lowercase()).starts_with(p))
                    {
                        return Err("protected target".into());
                    }
                    rename(&f, &dst)?;
                }
            }
            Ok(true)
        })
    }
}
#[cfg(test)]
#[test]
fn public_weights_only() {
    assert!(source_ok(
        "https://huggingface.co/org/demo/resolve/main/example.gguf"
    ));
    for url in [
        "https://huggingface.co/org/demo/resolve/main/example.gguf?token=redacted",
        "https://user@huggingface.co/org/demo/resolve/main/example.gguf",
        "https://huggingface.co/org/demo/resolve/main/../demo.gguf",
        "https://huggingface.co/org/demo/resolve/main/a-01-of-02.safetensors",
        "https://huggingface.co/org/demo/resolve/main/model.py",
    ] {
        assert!(!source_ok(url))
    }
}

#[cfg(test)]
#[test]
#[ignore = "explicit disposable two-file directory and isolated Worker"]
fn weight_round_trip() -> Result<()> {
    let state = tempfile::tempdir()?;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let dir = state.path();
    let image = &super::recovery_tests::worker()?;
    let original = root.join("sample.gguf");
    let disabled = root.join(format!("sample.gguf{SUFFIX}"));
    let flow = r#"{"1":{"class_type":"Loader","inputs":{"model":"other.gguf"}}}"#;
    fs::write(&original, b"fixture-weight")?;
    fs::write(root.join("workflow.json"), flow)?;
    let current = || -> Result<_> {
        let grant = Grant::local(root, &[dir.to_owned()], true)?;
        let run = crate::scan(dir, image, &grant, |_| {})?.id;
        let rows = crate::model_page(dir, run, "", 0)?;
        assert_eq!(rows.len(), 1);
        Ok(Target {
            dir,
            root,
            image,
            run,
            entry: rows[0].entry,
        })
    };
    let target = current()?;
    let register = || Action::Register {
        source: "https://huggingface.co/example/repo/resolve/main/sample.gguf".into(),
    };
    let hold = || Action::Hold {
        workflow: flow.into(),
    };
    let disable = || Action::Disable {
        workflow: flow.into(),
    };
    assert!(target.apply(hold(), |_| panic!(), || true).is_err());
    assert!(!target.apply(disable(), |_| false, || true)?);
    assert!(
        target
            .apply(
                Action::Disable {
                    workflow: flow.replace("other", "sample")
                },
                |_| true,
                || true
            )
            .is_err()
    );
    assert!(
        target
            .apply(
                Action::Disable {
                    workflow: flow.replace("other", "delta")
                },
                |_| true,
                || true
            )
            .is_err()
    );
    assert!(target.apply(disable(), |_| true, || true)?);
    assert!(!original.exists());
    assert_eq!(fs::read(&disabled)?, b"fixture-weight");
    let paused = current()?;
    fs::write(&original, b"occupied")?;
    assert!(paused.apply(Action::Enable, |_| true, || true).is_err());
    assert_eq!(fs::read(&original)?, b"occupied");
    fs::remove_file(&original)?;
    assert!(paused.apply(Action::Enable, |_| true, || true)?);
    let active = current()?;
    assert!(active.apply(register(), |_| true, || true)?);
    let file_id = || crate::review::checkout_identity(&fs::File::open(&original)?);
    let registered_id = file_id()?;
    assert!(active.apply(hold(), |_| true, || true)?);
    assert!(!original.exists());
    let id = records(dir)?.holds[0].id;
    assert!(present(dir, root, id)?);
    restore(dir, root, id, image)?;
    assert_eq!(file_id()?, registered_id);
    assert_eq!(fs::read(&original)?, b"fixture-weight");
    fs::remove_dir(root.join(".wumode-vault-hold"))?;
    let again = current()?;
    assert!(again.apply(register(), |_| true, || true)?);
    assert!(again.apply(hold(), |_| true, || true)?);
    let id = records(dir)?.holds[0].id;
    let db = database(dir)?;
    let saved: Vec<u8> = db.query_row(
        "SELECT sealed FROM weight_receipts WHERE hold=?",
        [id],
        |r| r.get(0),
    )?;
    db.execute(
        "UPDATE weight_receipts SET sealed=zeroblob(4) WHERE hold=?",
        [id],
    )?;
    assert!(
        Disposal::review(dir, root, id, Mode::Held)?
            .confirmed(image, || true)
            .is_err()
    );
    assert!(present(dir, root, id)?);
    db.execute(
        "UPDATE weight_receipts SET sealed=? WHERE hold=?",
        params![saved, id],
    )?;
    let purge = Disposal::review(dir, root, id, Mode::Held)?;
    purge.confirmed(image, || true)?;
    assert_eq!(records(dir)?.recoverable.len(), 1);
    assert!(!recovery::restore_from(
        dir,
        root,
        id,
        image,
        |_| false,
        &|| true,
        |_, _| panic!()
    )?);
    for bytes in [
        &b"short"[..],
        &b"fixture-weighX"[..],
        &b"fixture-weight-long"[..],
    ] {
        assert!(
            recovery::restore_from(
                dir,
                root,
                id,
                image,
                |_| true,
                &|| true,
                |_, sink| sink(bytes)
            )
            .is_err()
        );
        assert!(!original.exists());
        assert_eq!(records(dir)?.recoverable.len(), 1);
    }
    assert!(
        recovery::restore_from(
            dir,
            root,
            id,
            image,
            |_| true,
            &|| true,
            |_, sink| {
                sink(b"fixture")?;
                Err("transport interrupted".into())
            }
        )
        .is_err()
    );
    assert!(
        !fs::read_dir(root)?.any(|f| f.unwrap().file_name().to_string_lossy().ends_with(".part"))
    );
    assert!(recovery::restore_from(
        dir,
        root,
        id,
        image,
        |_| true,
        &|| true,
        |_, sink| sink(b"fixture-weight")
    )?);
    assert_eq!(fs::read(&original)?, b"fixture-weight");
    assert!(records(dir)?.recoverable.is_empty());
    assert!(
        recovery::restore_from(dir, root, id, image, |_| true, &|| true, |_, _| panic!()).is_err()
    );
    fs::create_dir(root.join(".git"))?;
    assert!(active.apply(register(), |_| true, || true).is_err());
    Ok(())
}
