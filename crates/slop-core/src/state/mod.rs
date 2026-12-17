use crate::paths;
use rustix::fs::OFlags;
use serde::{Serialize, de::DeserializeOwned};
use std::fs::OpenOptions;
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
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
            paths::check_file(&file, 0o077)?;
            if file.metadata()?.len() > LIMIT {
                return Err(ErrorKind::FileTooLarge.into());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // Reject dangling symlinks rather than replacing them silently.
            if path.symlink_metadata().is_ok() {
                return Err(io::Error::new(
                    ErrorKind::PermissionDenied,
                    "unsafe file owner, type or mode",
                ));
            }
        }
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
