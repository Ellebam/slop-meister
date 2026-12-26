use rustix::fs::{self, AtFlags, FileType, FlockOperation, Mode, OFlags};
use serde_json::Value;
use slop_core::Command;
use std::{
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Component, Path},
    time::{SystemTime, UNIX_EPOCH},
};

pub const COMMANDS: &[Command] = &[Command {
    path: &["hologram", "cleanup"],
    flags: &[("config", 1)],
}];
pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub(crate) const MAX: u64 = 64 * 1024 * 1024;
const RETENTION: i64 = 7 * 24 * 60 * 60;
pub(crate) const UNKNOWN: &str = "GROVE_UNEXPECTED_ENTRY";

pub(super) fn directory(path: &Path) -> Result<File> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut folder = File::open("/")?;
    for part in path.strip_prefix("/")?.components() {
        let Component::Normal(name) = part else {
            return Err("invalid path".into());
        };
        folder = fs::openat(&folder, name, flags, Mode::empty())?.into();
    }
    Ok(folder)
}

pub(super) fn open(path: &Path) -> Result<File> {
    let dir = directory(path.parent().ok_or("parent")?)?;
    let file: File = fs::openat(
        dir,
        path.file_name().ok_or("name")?,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into();
    let m = file.metadata()?;
    if !m.is_file() || m.nlink() != 1 {
        return Err("unsafe file".into());
    }
    Ok(file)
}

pub(crate) fn config(path: &Path) -> Result<Value> {
    let file = open(path)?;
    let m = file.metadata()?;
    if (m.uid() != 0 && m.uid() != rustix::process::getuid().as_raw())
        || m.mode() & 0o022 != 0
        || m.len() > 1024
    {
        return Err("unsafe settings".into());
    }
    let mut cfg: Value = serde_json::from_reader(file.take(1025))?;
    if cfg
        .as_object()
        .ok_or("settings")?
        .keys()
        .any(|k| !matches!(k.as_str(), "directory" | "host" | "base_url"))
    {
        return Err("unexpected setting".into());
    }
    static ORIGIN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^https://[a-z0-9][a-z0-9.-]*\.ts\.net:8443/?$").unwrap()
    });
    let url = cfg["base_url"].as_str().ok_or("url")?;
    if url.len() > 256 || !ORIGIN.is_match(url) {
        return Err("invalid origin".into());
    }
    cfg["base_url"] = Value::from(url.trim_end_matches('/'));
    Ok(cfg)
}

pub(super) fn lock(cfg: &Value) -> Result<(File, File)> {
    let dir = directory(Path::new(cfg["directory"].as_str().ok_or("directory")?))?;
    let m = dir.metadata()?;
    let uid = rustix::process::getuid().as_raw();
    if m.uid() != uid || m.mode() & 0o022 != 0 {
        return Err("unsafe directory".into());
    }
    let lock: File = fs::openat(
        &dir,
        ".lock",
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?
    .into();
    let m = lock.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != uid || m.mode() & 0o077 != 0 {
        return Err("unsafe lock".into());
    }
    fs::flock(&lock, FlockOperation::LockExclusive)?;
    Ok((dir, lock))
}

pub(super) fn prune(dir: &File, keep: Option<&str>) -> Result<(usize, u64)> {
    let mut files = vec![];
    let mut size = 0u64;
    let is_page = |name: &str| {
        name.strip_suffix(".html")
            .is_some_and(|s| slop_core::api::hex::is_lower_hex(s, 32))
    };
    let is_part = |name: &str| {
        name.strip_prefix('.')
            .and_then(|s| s.strip_suffix(".part"))
            .is_some_and(|s| slop_core::api::hex::is_lower_hex(s, 32))
    };
    for entry in fs::Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_str().map_err(|_| UNKNOWN)?;
        if matches!(name, "." | ".." | ".lock") {
            continue;
        }
        let m = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(m.st_mode) != FileType::RegularFile
            || m.st_uid != rustix::process::getuid().as_raw()
            || m.st_nlink != 1
            || !(is_part(name) || is_page(name))
        {
            return Err(UNKNOWN.into());
        }
        let bytes = u64::try_from(m.st_size)?;
        size = size.checked_add(bytes).ok_or("size")?;
        files.push((m.st_mtime, name.to_owned(), bytes));
    }
    // Complete inventory before any unlink, even for abandoned partial files.
    let cutoff = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64 - RETENTION;
    files.sort_unstable_by(|a, b| (!a.1.starts_with('.'), a).cmp(&(!b.1.starts_with('.'), b)));
    let mut removed = 0;
    for (time, name, bytes) in files {
        if Some(name.as_str()) != keep && (time < cutoff || size > MAX || name.starts_with('.')) {
            fs::unlinkat(dir, name.as_str(), AtFlags::empty())?;
            size -= bytes;
            removed += 1;
        }
    }
    Ok((removed, size))
}

pub(crate) fn run(cfg: &Value) -> Result<String> {
    let (dir, _lock) = lock(cfg)?;
    let (n, size) = prune(&dir, None)?;
    Ok(format!(
        "Holodeck cleanup: removed {n} pages, retained {size} bytes"
    ))
}
