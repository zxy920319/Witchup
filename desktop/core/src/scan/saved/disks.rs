//! Fixed local disks. Probe capacity only. Reopen and verify the volume before a scan.
use super::*;
use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;

#[derive(serde::Serialize)]
pub struct Disk {
    pub letter: char,
    pub token: String,
    pub total: u64,
    pub free: u64,
}
fn probe(dir: &Path, letter: char, hash: bool) -> Result<(Disk, Grant)> {
    if !letter.is_ascii_uppercase() {
        return Err("invalid drive".into());
    }
    let path = [letter as u16, 58, 92, 0];
    if unsafe { GetDriveTypeW(path.as_ptr()) } != DRIVE_FIXED {
        return Err("not fixed".into());
    }
    let root = PathBuf::from(format!("{letter}:\\"));
    let grant = Grant::local(&root, &[dir.to_owned()], hash)?;
    let (actual, total, free) = grant.capacity()?;
    if actual != letter || total == 0 || free > total {
        return Err("drive changed".into());
    }
    let token = format!("{:x}", Sha256::digest(grant.scope()?));
    Ok((
        Disk {
            letter,
            token,
            total,
            free,
        },
        grant,
    ))
}
pub fn list(dir: &Path) -> Vec<Disk> {
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .filter_map(|(_, letter)| probe(dir, letter, false).ok().map(|(disk, _)| disk))
        .collect()
}
pub fn selected(
    dir: &Path,
    selection: &[(char, String)],
    hash: bool,
) -> Result<Vec<([u8; 16], Grant)>> {
    if !(1..=26).contains(&selection.len()) {
        return Err("empty selection".into());
    }
    let mut batch = Vec::new();
    for (letter, token) in selection {
        let (disk, grant) = probe(dir, *letter, hash)?;
        let id: [u8; 16] = grant.scope()?[..16].try_into()?;
        if disk.token != *token || batch.iter().any(|(other, _)| other == &id) {
            return Err("stale or duplicate drive".into());
        }
        batch.push((id, grant))
    }
    Ok(batch)
}
#[cfg(test)]
#[test]
#[ignore = "Read local disk capacity and verify grants without enumerating files"]
fn drive_selection() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let disks = list(dir);
    let pairs = disks
        .iter()
        .map(|d| (d.letter, d.token.clone()))
        .collect::<Vec<_>>();
    println!(
        "fixed disks {:?}",
        disks.iter().map(|d| d.letter).collect::<Vec<_>>()
    );
    assert!(pairs.iter().any(|d| d.0 == 'C'));
    assert_eq!(selected(dir, &pairs, false)?.len(), pairs.len());
    assert!(selected(dir, &[pairs[0].clone(), pairs[0].clone()], false).is_err());
    assert!(selected(dir, &[('C', "stale".into())], false).is_err());
    assert!(selected(dir, &[('/', "bad".into())], false).is_err());
    Ok(())
}
