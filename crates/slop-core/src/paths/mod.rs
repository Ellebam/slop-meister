use crate::release::Digest;
use rustix::fs::OFlags;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub struct Paths(PathBuf);

impl Paths {
    pub fn new(home: &Path) -> io::Result<Self> {
        if !home.is_absolute() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "expected absolute home",
            ));
        }
        Ok(Self(home.to_owned()))
    }
    pub fn config(&self) -> PathBuf {
        self.0.join(".config/slop")
    }
    pub fn overlay(&self) -> PathBuf {
        self.config().join("overlay")
    }
    pub fn data(&self) -> PathBuf {
        self.0.join(".local/share/slop")
    }
    pub fn state(&self) -> PathBuf {
        self.0.join(".local/state/slop")
    }
    pub fn release(&self, digest: &Digest) -> PathBuf {
        self.data()
            .join("releases")
            .join(digest.as_str())
            .join("slop")
    }
    pub(crate) fn expand(&self, path: &str) -> io::Result<PathBuf> {
        let path = Path::new(path);
        if path.is_absolute() {
            return Ok(path.to_owned());
        }
        match path.strip_prefix("~") {
            Ok(relative) => Ok(self.0.join(relative)),
            Err(_) => Err(io::Error::new(
                ErrorKind::InvalidData,
                "expected absolute or home-relative path",
            )),
        }
    }
}

pub(crate) fn check_file(file: &File, forbidden: u32) -> io::Result<()> {
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.mode() & forbidden != 0
    {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "unsafe file owner, type or mode",
        ));
    }
    Ok(())
}

// The inventory may be a link into the overlay. Pinned state must be private and direct.
pub(crate) fn read(path: &Path, limit: u64, private: bool) -> io::Result<Vec<u8>> {
    let mut flags = OFlags::NONBLOCK | OFlags::NOCTTY;
    if private {
        flags |= OFlags::NOFOLLOW;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)?;
    check_file(&file, if private { 0o077 } else { 0o022 })?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

pub(crate) fn optional(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    match read(path, limit, false) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err)
            if err.kind() == ErrorKind::NotFound
                && path
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}
