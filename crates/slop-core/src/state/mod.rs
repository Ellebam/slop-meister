use crate::paths;
use rustix::fs::OFlags;
use serde::{Serialize, de::DeserializeOwned};
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const LIMIT: u64 = 1024 * 1024;

pub fn load<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    let bytes = paths::read(path, LIMIT, true)?;
    serde_json::from_slice(&bytes)
        .map_err(|_| io::Error::new(ErrorKind::InvalidData, "invalid session state"))
}

pub fn save(path: &Path, state: &impl Serialize) -> io::Result<()> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    match OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
    {
        Ok(file) => {
            paths::check_file(&file, path, 0o077)?;
            if file.metadata()?.len() > LIMIT {
                return Err(ErrorKind::FileTooLarge.into());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let bytes = serde_json::to_vec(state)
        .map_err(|_| io::Error::new(ErrorKind::InvalidData, "cannot encode session state"))?;
    if bytes.len() as u64 > LIMIT {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let mut tmp = NamedTempFile::new_in(path.parent().ok_or(ErrorKind::InvalidInput)?)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

/// Every workspace that a launch record below `root` names. A record can outlive its workspace.
pub fn workspaces(root: &Path) -> io::Result<BTreeSet<PathBuf>> {
    records(root)?.into_iter().collect()
}

/// The workspace of each launch record below `root`, or why that record names none.
pub fn records(root: &Path) -> io::Result<Vec<io::Result<PathBuf>>> {
    let mut found = Vec::new();
    for dir in ["launch-refs", "launch"] {
        let rows = match root.join(dir).read_dir() {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            rows => rows?,
        };
        for row in rows {
            let path = row?.path();
            // A stopped write leaves a temporary file behind. It is no record.
            if !path
                .extension()
                .is_some_and(|e| e == "json" || e == "stopped")
            {
                continue;
            }
            match load::<serde_json::Value>(&path) {
                Ok(record) if record["workspace"].is_string() => {
                    found.push(Ok(record["workspace"].as_str().unwrap().into()));
                }
                // Another session can retire a record after the listing.
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                _ => found.push(Err(io::Error::other(format!(
                    "unreadable launch record {}. Look at it, then move it away",
                    path.display()
                )))),
            }
        }
    }
    Ok(found)
}
