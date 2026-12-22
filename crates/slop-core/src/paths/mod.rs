use crate::release::Digest;
use rustix::fs::{OFlags, fgetxattr};
use rustix::io::Errno;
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
    /// Only the overlay entry itself may link to a private checkout.
    pub fn overlay_root(&self) -> io::Result<PathBuf> {
        let path = self.overlay();
        if self.0.join(".config").is_symlink() || self.config().is_symlink() {
            return Err(io::Error::other("unsafe configuration directory"));
        }
        let root = match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(e),
            Ok(m) if m.is_symlink() => path.canonicalize()?,
            Ok(_) => path,
        };
        let m = root.symlink_metadata()?;
        if !m.is_dir() || m.uid() != rustix::process::getuid().as_raw() || m.mode() & 0o022 != 0 {
            return Err(io::Error::other("unsafe overlay root"));
        }
        for name in [
            "config.toml",
            "permissions.toml",
            "spine.toml",
            "plots",
            "skills",
            "slop",
            "bots.toml",
            "slop/bots.toml",
        ] {
            if root.join(name).is_symlink() {
                return Err(io::Error::other("unsafe link inside overlay"));
            }
        }
        if root.join("bots.toml").try_exists()? && root.join("slop/bots.toml").try_exists()? {
            return Err(io::Error::other("two bot manifests in overlay"));
        }
        Ok(root)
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

/// Forbids write by others, and by the group if anyone but this login may be in it.
pub const OWN_GROUP: u32 = 0o002;

pub fn check_file(file: &File, path: &Path, mut forbidden: u32) -> io::Result<()> {
    let meta = file.metadata()?;
    let mode = meta.mode() & 0o7777;
    // Only a clear "no such attribute" proves that no ACL adds writers.
    let acl = || fgetxattr(file, "system.posix_acl_access", &mut [0u8; 0]) != Err(Errno::NODATA);
    if forbidden == OWN_GROUP && mode & 0o020 != 0 && (acl() || !private_group(meta.gid())) {
        forbidden = 0o022;
    }
    let fault = if !meta.is_file() {
        "type, expected a regular file".into()
    } else if meta.uid() != rustix::process::getuid().as_raw() {
        "owner, expected your own file".into()
    } else if mode & forbidden != 0 {
        format!("mode {mode:04o}, run chmod {:04o}", mode & !forbidden)
    } else {
        return Ok(());
    };
    // Debug output escapes the path, which can come from an argument.
    let text = format!("unsafe file {fault}: {path:?}");
    Err(io::Error::new(ErrorKind::PermissionDenied, text))
}

/// Whether this is the login's own primary group with no other member, as umask 002 expects.
pub fn private_group(gid: u32) -> bool {
    let lookup = |args: &[&str]| {
        let mut getent = std::process::Command::new("/usr/bin/getent");
        let limit = std::time::Duration::from_secs(2);
        let out = crate::process::run(getent.args(args), limit, 1024 * 1024).ok()?;
        (out.code == 0).then(|| String::from_utf8(out.stdout).ok())?
    };
    let alone = || {
        let [uid, gid] = [rustix::process::getuid().as_raw(), gid].map(|n| n.to_string());
        let (users, groups) = (lookup(&["passwd"])?, lookup(&["group"])?);
        let mut owner = None;
        for row in users.lines() {
            let user: Vec<_> = row.split(':').collect();
            if *user.get(3)? == gid {
                owner = Some((user[2] == uid).then_some(user[0])?);
            }
        }
        // Several group rows can share one GID. Members of each row can write.
        let same = |row: &&str| row.split(':').nth(2) == Some(&gid);
        let mut rows = groups.lines().filter(same).peekable();
        let own = |n: &str| n.is_empty() || Some(n) == owner;
        let private = |row: &str| row.split(':').nth(3).is_some_and(|m| m.split(',').all(own));
        Some(owner.is_some() && rows.peek().is_some() && rows.all(private))
    };
    cfg!(target_os = "linux") && gid == rustix::process::getgid().as_raw() && alone() == Some(true)
}

// The inventory may be a link into the overlay. Pinned state must be private and direct.
pub(crate) fn read(path: &Path, limit: u64, private: bool) -> io::Result<Vec<u8>> {
    read_mode(path, limit, if private { 0o077 } else { 0o022 })
}

pub fn read_mode(path: &Path, limit: u64, forbidden: u32) -> io::Result<Vec<u8>> {
    let mut flags = OFlags::NONBLOCK | OFlags::NOCTTY;
    if forbidden == 0o077 {
        flags |= OFlags::NOFOLLOW;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)?;
    check_file(&file, path, forbidden)?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

pub fn optional(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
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
