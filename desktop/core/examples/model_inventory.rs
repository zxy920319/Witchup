//! T-V37 parity probe. Generated samples only.
use sha2::{Digest, Sha256};
use witchup_core::models::review::*;
use witchup_core::{Grant, Image, Result, model_page, scan};
fn verify(dir: &std::path::Path, run: i64, write: bool) -> Result<()> {
    let models = model_page(dir, run, "", 0)?;
    let a = models
        .iter()
        .find(|r| r.path.ends_with("FP16.safetensors"))
        .unwrap()
        .entry;
    let b = models
        .iter()
        .find(|r| r.path.ends_with("BF16.PT"))
        .unwrap()
        .entry;
    let graph = r#"{"1":{"class_type":"Loader","inputs":{"model":"Alpha-v1.2-FP16.safetensors"}},"2":{"class_type":"Sampler","inputs":{"source":["1",0]}},"3":{"class_type":"Decoder","inputs":{"model":"missing.pt"}}}"#;
    let links = analyze(dir, run, graph)?;
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].matches.len(), 1);
    assert_eq!(links[0].downstream, [2]);
    assert!(links[1].matches.is_empty());
    assert!(analyze(dir, run, "{").is_err());
    if write {
        let input = r#"{"Alpha-v1.2-FP16.safetensors":{"alternative":"Demo","note":"candidate","source":"https://huggingface.co/example/demo"}}"#;
        assert!(!import(dir, input, |_| false)?);
        assert!(import(dir, input, |n| n == 1)?);
        for invalid in [
            "{}".to_owned(),
            input.replace("https:", "http:"),
            input.replace("candidate", ""),
        ] {
            assert!(import(dir, &invalid, |_| panic!()).is_err());
            assert!(detail(dir, run, a)?.candidate.is_some());
        }
        assert!(benchmark(dir, run, a, "4 GiB / 3 s", |_| true)?);
        assert!(benchmark(dir, run, b, "6 GiB / 5 s", |_| true)?);
        assert!(!benchmark(dir, run, b, "", |_| false)?);
    }
    assert!(detail(dir, run, a)?.candidate.is_some());
    assert!(detail(dir, run, b)?.candidate.is_none());
    assert_eq!(detail(dir, run, a)?.note.as_deref(), Some("4 GiB / 3 s"));
    assert_eq!(detail(dir, run, b)?.note.as_deref(), Some("6 GiB / 5 s"));
    assert!(detail(dir, run + 1, a).is_err());
    Ok(())
}
fn main() -> Result<()> {
    let root = std::env::current_dir()?;
    if !root
        .file_name()
        .is_some_and(|s| s.to_string_lossy().starts_with("v37-new-"))
    {
        return Err("fixture required".into());
    }
    if std::env::args().nth(1).as_deref() == Some("--pair") {
        return pair(&root);
    }
    if let Some(state) = std::env::args_os().nth(1) {
        let dir = std::path::Path::new(&state);
        if !dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .starts_with("model-review-test-")
        {
            return Err("temporary state required".into());
        }
        return verify(dir, 1, false);
    }
    let path = std::env::current_exe()?
        .parent()
        .and_then(|p| p.parent())
        .ok_or("worker")?
        .join("witchup-file-worker.exe");
    let digest = Sha256::digest(std::fs::read(&path)?).into();
    let state = tempfile::Builder::new()
        .prefix("model-review-test-")
        .tempdir()?;
    let scan = scan(
        state.path(),
        &Image { path, digest },
        &Grant::local(&root, &[], false)?,
        |_| {},
    )?;
    if scan.files != 16 || scan.errors + scan.offline + scan.links != 0 {
        return Err("incomplete".into());
    }
    verify(state.path(), scan.id, true)?;
    assert!(
        std::process::Command::new(std::env::current_exe()?)
            .arg(state.path())
            .env_clear()
            .env("SystemRoot", std::env::var("SystemRoot")?)
            .status()?
            .success()
    );
    let rows = model_page(state.path(), scan.id, "", 0)?
        .into_iter()
        .map(|r| {
            (
                r.path,
                r.bytes,
                r.precision.unwrap_or_else(|| "未知".into()),
            )
        })
        .collect::<Vec<_>>();
    println!("{}", serde_json::to_string(&rows)?);
    Ok(())
}
fn pair(first: &std::path::Path) -> Result<()> {
    use witchup_core::saved;
    let second = std::env::args_os()
        .nth(2)
        .map(std::path::PathBuf::from)
        .ok_or("second")?;
    if !second
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .starts_with("v37-new-")
        || first.components().next() == second.components().next()
    {
        return Err("two temporary drives required".into());
    }
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let ids = [saved::remember(dir, first)?, saved::remember(dir, &second)?];
    let child = saved::remember(dir, &first.join("weights"))?;
    assert!(saved::batch(dir, &[ids[0], child], false, |_| true).is_err());
    assert!(saved::batch(dir, &[ids[0], ids[0]], false, |_| true).is_err());
    let path = std::env::current_exe()?
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("witchup-file-worker.exe");
    let digest = Sha256::digest(std::fs::read(&path)?).into();
    let image = Image { path, digest };
    let mut scans = Vec::new();
    for grant in saved::batch(dir, &ids, false, |_| true)? {
        let run = scan(dir, &image, &grant, |_| {})?;
        assert_eq!(run.status, "complete");
        scans.push(saved::ModelList::capture(dir, &grant, &run)?);
        let id = run.id;
        let graph = r#"{"1":{"class_type":"Loader","inputs":{"model":"a/demo.gguf"}},"2":{"class_type":"Sampler","inputs":{"source":["1",0]}},"3":{"class_type":"Decoder","inputs":{"model":"missing.pt"}}}"#;
        let links = analyze(dir, id, graph)?;
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].matches.len(), 2);
        assert_eq!(links[0].node, 1);
        assert_eq!(links[0].downstream, [2]);
        assert_eq!(links[1].node, 3);
        assert!(links[1].matches.is_empty());
        assert!(analyze(dir, id, "{").is_err());
    }
    assert!(model_page(dir, 1, "", 0).is_err());
    let mut combined = Vec::new();
    for (index, list) in scans.into_iter().enumerate() {
        for row in list.page(dir, 0)? {
            combined.push((
                index,
                row.path,
                row.bytes,
                row.precision.unwrap_or_else(|| "未知".into()),
            ));
        }
    }
    println!("{}", serde_json::to_string(&combined)?);
    Ok(())
}
