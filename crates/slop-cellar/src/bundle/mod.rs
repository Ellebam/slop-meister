use crate::repo::{Repo, Result, fail, usage};
use std::{fs, path::PathBuf, time::Duration};

pub(crate) fn path(r: &Repo) -> Result<PathBuf> {
    if cfg!(target_os = "macos") && r.mode == "drive" {
        return Ok(crate::drive::backups(r)?
            .join(format!("vault-history-{}.bundle", crate::drive::alias(r)?)));
    }
    Ok(r.config
        .get("paths.bundle")
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
        .unwrap_or(
            r.dir
                .parent()
                .ok_or_else(usage)?
                .join("vault-history.bundle"),
        ))
}
pub(crate) fn save(r: &Repo) -> Result<&'static str> {
    let dest = path(r)?;
    let parent = dest.parent().ok_or_else(usage)?;
    fs::create_dir_all(parent)?;
    if parent.canonicalize()?.starts_with(r.root.canonicalize()?) {
        return Err(fail("bundle inside cellar"));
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
