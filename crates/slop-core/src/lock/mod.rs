use crate::paths::check_file;
use rustix::fs::OFlags;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

#[must_use = "the lock is released when the handle is dropped"]
pub struct Lock {
    file: File,
    shared: bool,
    has_holder: bool,
}

impl Lock {
    pub fn acquire(path: &Path) -> io::Result<Self> {
        Self::acquire_mode(path, false)
    }

    pub fn acquire_shared(path: &Path) -> io::Result<Self> {
        Self::acquire_mode(path, true)
    }

    fn verify_identity(file: &File, path: &Path) -> io::Result<()> {
        let actual = file.metadata()?;
        let target = path.symlink_metadata()?;
        if actual.nlink() != 1 || (actual.dev(), actual.ino()) != (target.dev(), target.ino()) {
            return Err(io::Error::new(ErrorKind::InvalidData, "lock file changed"));
        }
        Ok(())
    }

    /// Non-locking safety check for an existing lock file (absent is safe).
    pub fn check(path: &Path) -> io::Result<()> {
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
            Ok(_) => (),
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
            .open(path)?;
        check_file(&file, 0o077)?;
        Self::verify_identity(&file, path)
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
        Self::verify_identity(&file, path)?;
        if shared {
            file.try_lock_shared()?;
        } else {
            file.try_lock()?;
        }
        Self::verify_identity(&file, path)?;
        Ok(Self {
            file,
            shared,
            has_holder: false,
        })
    }

    /// Record the current exclusive holder in the existing lock file for busy diagnostics.
    pub fn set_holder(&mut self, label: &str) {
        if self.shared {
            return;
        }
        let text = format!("pid={} {label}\n", std::process::id());
        if self.file.set_len(0).is_ok()
            && self.file.seek(SeekFrom::Start(0)).is_ok()
            && self.file.write_all(text.as_bytes()).is_ok()
        {
            self.has_holder = true;
        }
    }

    /// Best-effort bounded read of the last recorded holder from a safe regular lock file.
    pub fn read_holder(path: &Path) -> Option<String> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
            .open(path)
            .ok()?;
        check_file(&file, 0o077).ok()?;
        Self::verify_identity(&file, path).ok()?;
        let mut bytes = Vec::new();
        file.take(256).read_to_end(&mut bytes).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if self.has_holder {
            let _ = self.file.set_len(0);
        }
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

#[test]
fn holder_truncates_clears_on_drop_and_rejects_shared_or_fifo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.lock");
    let mut guard = Lock::acquire(&path).unwrap();
    guard.set_holder("very-long-operation-name");
    assert_eq!(
        Lock::read_holder(&path).as_deref(),
        Some(format!("pid={} very-long-operation-name", std::process::id()).as_str())
    );
    guard.set_holder("short");
    assert_eq!(
        Lock::read_holder(&path).as_deref(),
        Some(format!("pid={} short", std::process::id()).as_str())
    );
    drop(guard);
    assert_eq!(Lock::read_holder(&path), None);

    let mut shared = Lock::acquire_shared(&path).unwrap();
    shared.set_holder("ignored");
    assert_eq!(Lock::read_holder(&path), None);
    drop(shared);

    let fifo = dir.path().join("fifo.lock");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(Lock::read_holder(&fifo), None);
}
