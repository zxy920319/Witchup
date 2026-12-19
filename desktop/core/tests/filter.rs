//! Public page API must reject malformed filters before opening either store.
use witchup_core::{Result, page};

#[test]
fn filter_rejects_embedded_nul_and_limits_utf8_bytes() -> Result<()> {
    for s in ["a\0b".to_owned(), "\0".to_owned(), "é".repeat(257)] {
        let dir = tempfile::tempdir()?;
        assert!(page(dir.path(), 1, &s, 0).is_err());
        assert!(witchup_core::model_page(dir.path(), 1, &s, 0).is_err());
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);
    }
    for s in [String::new(), "é".repeat(256), "a".repeat(512)] {
        let dir = tempfile::tempdir()?;
        let err = page(dir.path(), 1, &s, 0).err().ok_or("no scan")?;
        assert_eq!(err.to_string(), "snapshot expired");
    }
    Ok(())
}
