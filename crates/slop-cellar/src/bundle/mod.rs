use crate::repo::{Repo, Result, fail, usage};
use std::{fs, path::PathBuf, time::Duration};

/// The copy that survives the loss of this disk, when the host has a place for one.
pub(crate) fn outside(r: &Repo) -> Result<Option<PathBuf>> {
    if let Some(file) = r.config.get("paths.bundle").and_then(|v| v.as_str()) {
        return Ok(Some(file.into()));
    }
    if cfg!(target_os = "macos") && r.mode == "drive" {
        let name = format!("vault-history-{}.bundle", crate::drive::alias(r)?);
        return Ok(Some(crate::drive::backups(r)?.join(name)));
    }
    Ok(None)
}
pub(crate) fn save(r: &Repo) -> Result<&'static str> {
    let dest = match outside(r)? {
        Some(file) => file,
        None => r
            .dir
            .parent()
            .ok_or_else(usage)?
            .join("vault-history.bundle"),
    };
    let parent = dest.parent().ok_or_else(usage)?;
    fs::create_dir_all(parent)?;
    if parent.canonicalize()?.starts_with(r.root.canonicalize()?) {
        return Err(fail("bundle inside mainframe"));
    }
    if let Ok(meta) = dest.symlink_metadata() {
        if !meta.is_file() {
            return Err(fail("unsafe bundle"));
        }
        if meta
            .modified()?
            .elapsed()
            .is_ok_and(|age| age < Duration::from_secs(23 * 3600))
        {
            return Ok("bundle current");
        }
        let file = dest.to_str().ok_or_else(usage)?;
        r.git(&["bundle", "verify", file])?;
        let heads = r.git(&["bundle", "list-heads", file])?;
        if heads.is_empty() {
            return Err(fail("empty bundle kept"));
        }
        for line in heads.lines() {
            let (id, _) = line.split_once(' ').ok_or_else(usage)?;
            let refs = r.output(&["for-each-ref", "--count=1", "--contains", id])?;
            if refs.code != 0 || refs.stdout.is_empty() {
                return Err(fail("older history kept"));
            }
        }
    }
    let tmp = tempfile::tempdir_in(parent)?;
    let file = tmp.path().join("history.bundle");
    let name = file.to_str().ok_or_else(usage)?;
    r.git(&["bundle", "create", name, "--all"])?;
    r.git(&["bundle", "verify", name])?;
    fs::File::open(&file)?.sync_all()?;
    fs::rename(file, dest)?;
    Ok("bundle saved")
}
