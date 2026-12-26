use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "drive-sync"],
    flags: &[("resync", 0)],
}];

use crate::repo::{Repo, Result, fail, usage};
use rustix::fs::OFlags;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(crate) fn valid(alias: &str) -> bool {
    (1..=32).contains(&alias.len())
        && !alias.starts_with('-')
        && alias
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
pub(crate) fn alias(r: &Repo) -> Result<String> {
    let name = if let Some(value) = r.config.get("cellar.alias") {
        value.as_str().ok_or_else(usage)?.to_owned()
    } else {
        slop_core::hosts::own(&r.host)?
    };
    if !valid(&name) {
        return Err(fail("invalid mainframe alias"));
    }
    Ok(name)
}
pub(crate) fn read(file: &Path, max: u64) -> Result<String> {
    let mut f = fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(file)?;
    if !f.metadata()?.is_file() {
        return Err(fail("invalid regular file"));
    }
    let mut s = String::new();
    if Read::by_ref(&mut f).take(max + 1).read_to_string(&mut s)? as u64 > max {
        return Err(fail("file too large"));
    }
    Ok(s)
}
pub(crate) fn backups(r: &Repo) -> Result<PathBuf> {
    let root = if let Some(folder) = r.config.get("paths.documents").and_then(|v| v.as_str()) {
        PathBuf::from(folder)
    } else if r.root.is_symlink() || cfg!(target_os = "macos") {
        r.root
            .canonicalize()?
            .parent()
            .ok_or_else(usage)?
            .to_owned()
    } else {
        env::var_os("DRIVE_SYNC_DOCUMENTS")
            .map(PathBuf::from)
            .unwrap_or(PathBuf::from(env::var_os("HOME").ok_or_else(usage)?).join("My Drive"))
    };
    let dir = root.join("Backups");
    if !root.is_absolute() || !root.is_dir() || dir.is_symlink() {
        return Err(fail("invalid documents folder"));
    }
    Ok(dir)
}
pub(crate) fn publish(r: &Repo) -> Result<()> {
    let alias = alias(r)?;
    let dir = backups(r)?;
    fs::create_dir_all(&dir)?;
    let mut blobs = serde_json::Map::new();
    for row in r.git(&["ls-tree", "-rz", "HEAD"])?.split_terminator('\0') {
        let (meta, name) = row.split_once('\t').ok_or_else(usage)?;
        if meta.starts_with("100") {
            blobs.insert(
                name.into(),
                Value::from(meta.split_whitespace().last().ok_or_else(usage)?),
            );
        }
    }
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| fail("invalid clock"))?;
    let data = json!({"alias":alias,"committed":now.as_secs_f64(),"blobs":blobs});
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(data.to_string().as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(dir.join(format!("vault-head-{alias}.json")))
        .map_err(|e| e.error)?;
    Ok(())
}
pub(crate) fn run(r: &Repo, resync: bool) -> Result<String> {
    if !cfg!(target_os = "linux") {
        return Err(fail("drive-sync requires Linux"));
    }
    let remote = r
        .config
        .get("cellar.drive.remote")
        .and_then(|v| v.as_str())
        .unwrap_or("drive:obsidian");
    if remote.starts_with('-') || !remote.contains(':') || remote.chars().any(char::is_control) {
        return Err(usage());
    }
    if resync {
        fs::create_dir_all(&r.root)?;
    }
    let state = r.state.join("drive-sync");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&state)?;
    if state.is_symlink() || state.canonicalize()?.starts_with(r.root.canonicalize()?) {
        return Err(fail("unsafe sync state"));
    }
    let version = crate::lease::run(
        std::process::Command::new("rclone").arg("version"),
        r.timeout,
        4096,
    )?;
    let parsed = String::from_utf8_lossy(&version.stdout)
        .lines()
        .next()
        .and_then(|s| s.strip_prefix("rclone v"))
        .and_then(|s| {
            s.split('.')
                .take(3)
                .map(str::parse::<u32>)
                .collect::<std::result::Result<Vec<_>, _>>()
                .ok()
        });
    if version.code != 0 || !parsed.is_some_and(|v| v.len() == 3 && v.as_slice() >= &[1, 74, 2]) {
        return Err(fail("rclone 1.74.2 or newer required"));
    }
    let mut sync = std::process::Command::new("rclone");
    sync.arg("bisync")
        .arg(&r.root)
        .arg(remote)
        .arg("--workdir")
        .arg(state)
        .args([
            "--max-delete",
            "2",
            "--conflict-resolve",
            "newer",
            "--conflict-loser",
            "num",
            "--conflict-suffix",
            "sync-conflict-linux,sync-conflict-drive",
            "--suffix-keep-extension",
            "--create-empty-src-dirs",
            "--drive-skip-gdocs",
            "--drive-skip-shortcuts",
            "--resilient",
            "--max-lock",
            "2m",
        ]);
    if resync {
        if r.root.read_dir()?.next().is_some() {
            return Err(crate::repo::Error(
                2,
                "--resync requires an empty mainframe".into(),
            ));
        }
        sync.args(["--resync", "--resync-mode", "newer"]);
    }
    let result = crate::lease::run(&mut sync, r.timeout, 4 * 1024 * 1024)?;
    let diagnostic = String::from_utf8_lossy(&result.stderr).to_lowercase();
    if result.code != 0
        && (diagnostic.contains("cannot find prior") || diagnostic.contains("must run --resync"))
    {
        return Err(fail(
            "missing or invalid Drive listings, preserve local files and run ikarus mainframe drive-sync --resync into an empty mainframe",
        ));
    }
    if result.code != 0 || diagnostic.contains("duplicate") {
        return Err(fail("Drive reconciliation stopped, inspect the mirror"));
    }
    Ok("Drive mirror synchronized\n".into())
}
