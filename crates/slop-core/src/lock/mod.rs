use crate::paths::check_file;
use rustix::fs::OFlags;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

#[must_use = "the lock is released when the handle is dropped"]
pub struct Lock {
    file: File,
}

impl Lock {
    pub fn acquire(path: &Path) -> io::Result<Self> {
        Self::acquire_mode(path, false)
    }

    pub fn acquire_shared(path: &Path) -> io::Result<Self> {
        Self::acquire_mode(path, true)
    }

    fn acquire_mode(path: &Path, shared: bool) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
            .open(path)?;
        check_file(&file, 0o077)?;
        if shared {
            file.try_lock_shared()?;
        } else {
            file.try_lock()?;
        }
        let actual = file.metadata()?;
        let target = path.symlink_metadata()?;
        if actual.nlink() != 1 || (actual.dev(), actual.ino()) != (target.dev(), target.ino()) {
            return Err(io::Error::new(ErrorKind::InvalidData, "lock file changed"));
        }
        Ok(Self { file })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // A concurrent fork can still hold this file description until exec.
        let _ = self.file.unlock();
    }
}

#[test]
fn release_does_not_wait_for_an_inherited_descriptor_to_close() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gate");
    let guard = Lock::acquire(&path).unwrap();
    let inherited = guard.file.try_clone().unwrap();
    drop(guard);
    drop(Lock::acquire(&path).unwrap());
    drop(inherited);
}
