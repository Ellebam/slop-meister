use crate::paths::check_file;
use rustix::fs::OFlags;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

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

    /// Retry a busy `acquire`, `acquire_shared` or a step that begins with one until `wait` has passed.
    pub fn within<T>(wait: Duration, acquire: impl Fn() -> io::Result<T>) -> io::Result<T> {
        let deadline = Instant::now() + wait;
        loop {
            match acquire() {
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(e);
                    }
                    std::thread::sleep(left.min(Duration::from_millis(50)));
                }
                result => return result,
            }
        }
    }

    /// Hold the installed releases below `data`. An update takes this lock for its switch and its
    /// clean-up. A launch shares it from the check of its release until its state names that release.
    pub fn releases(data: &Path, shared: bool) -> io::Result<Self> {
        let path = data.join("update.lock");
        let (wait, holder) = if shared {
            (15, "an update")
        } else {
            (60, "a launch or another update")
        };
        Self::within(Duration::from_secs(wait), || {
            Self::acquire_mode(&path, shared)
        })
        .map_err(|e| {
            let why = match e.kind() {
                ErrorKind::WouldBlock => {
                    format!("{holder} holds it. Run the same command again")
                }
                _ => e.to_string(),
            };
            io::Error::new(e.kind(), format!("cannot lock {path:?}: {why}"))
        })
    }

    fn verify_identity(file: &File, path: &Path) -> io::Result<()> {
        let actual = file.metadata()?;
        let target = path.symlink_metadata()?;
        if actual.nlink() != 1 || (actual.dev(), actual.ino()) != (target.dev(), target.ino()) {
            return Err(io::Error::new(ErrorKind::InvalidData, "lock file changed"));
        }
        Ok(())
    }

    /// The text of the locked file itself, also when its path leads to another file by now.
    pub fn read(&self) -> io::Result<Vec<u8>> {
        let (mut file, mut text) = (&self.file, vec![]);
        file.rewind()?;
        file.read_to_end(&mut text)?;
        Ok(text)
    }

    /// Replace the text of the locked file itself.
    pub fn write(&self, text: &[u8]) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.write_all_at(text, 0)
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
        check_file(&file, path, 0o077)?;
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
        check_file(&file, path, 0o077)?;
        Self::verify_identity(&file, path)?;
        if shared {
            file.try_lock_shared()?;
        } else {
            file.try_lock()?;
        }
        Self::verify_identity(&file, path)?;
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

#[test]
fn check_and_acquire_reject_fifo_and_contended_hardlink() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.lock");
    Lock::check(&path).unwrap();

    let guard = Lock::acquire(&path).unwrap();
    Lock::check(&path).unwrap();
    let hard = dir.path().join("hard.lock");
    std::fs::hard_link(&path, &hard).unwrap();
    assert_eq!(
        Lock::check(&path).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(
        Lock::acquire(&path).err().unwrap().kind(),
        ErrorKind::InvalidData
    );
    std::fs::remove_file(&hard).unwrap();
    drop(guard);

    let fifo = dir.path().join("fifo.lock");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(
        Lock::check(&fifo).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        Lock::acquire(&fifo).err().unwrap().kind(),
        ErrorKind::PermissionDenied
    );
}

#[test]
fn text_stays_in_the_locked_file_when_its_path_leads_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let [path, other] = ["place.lock", "other"].map(|name| dir.path().join(name));
    let lock = Lock::acquire(&path).unwrap();
    lock.write(b"a long text").unwrap();
    std::fs::write(&other, "mine").unwrap();
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&other, &path).unwrap();
    lock.write(b"short").unwrap();
    assert_eq!(lock.read().unwrap(), b"short");
    assert_eq!(std::fs::read(&other).unwrap(), b"mine");
}
