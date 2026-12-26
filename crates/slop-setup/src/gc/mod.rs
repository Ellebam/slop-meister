use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["node", "gc"],
        flags: &[],
    },
    Command {
        path: &["node", "server-gc"],
        flags: &[],
    },
];

use crate::{config, install};
use slop_core::{lock::Lock, paths::Paths, release::Digest};
use std::{fs, io, os::unix::fs::MetadataExt, path::Path, time::Duration};

fn young(age: Option<Duration>) -> bool {
    age.is_none_or(|d| d < Duration::from_secs(86400))
}

fn server(releases: &Path) -> io::Result<String> {
    install::parents(releases, false)?;
    let count = match releases.read_dir() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
        rows => rows?.count(),
    };
    Ok(format!(
        "kept {count} releases, role, rollback and running job references unavailable, removed 0"
    ))
}

pub(crate) fn run(shared: bool) -> io::Result<String> {
    if shared {
        if !rustix::process::getuid().is_root() {
            return Err(io::Error::other("server cleanup requires root"));
        }
        server(Path::new("/opt/slop/releases"))
    } else {
        let (kept, removed) = collect(&config::home()?)?;
        Ok(format!("kept {kept} releases, removed {removed}"))
    }
}

#[cfg(test)]
mod tests;

pub(crate) mod references;

/// Removes the releases that nothing uses. Any doubt keeps all of them.
pub(crate) fn collect(home: &Path) -> io::Result<(usize, usize)> {
    let paths = Paths::new(home)?;
    let releases = paths.data().join("releases");
    install::parents(&releases, false)?;
    if !releases.try_exists()? {
        return Ok((0, 0));
    }
    // Take no launch lock below this line. A launch takes its own lock first and then this one.
    let _guard = Lock::releases(&paths.data(), false)?;
    let pins = references::read(home, &paths)?;
    let mut kept = 0;
    let mut unused = vec![];
    for item in fs::read_dir(&releases)? {
        let path = item?.path();
        let changed = || io::Error::other(format!("unknown or changed release {path:?}"));
        let id = path.file_name().and_then(|n| n.to_str());
        let id = id.ok_or_else(changed)?.to_owned();
        let digest = Digest::try_from(id.clone()).map_err(|_| changed())?;
        let m = path.symlink_metadata()?;
        let uid = rustix::process::getuid().as_raw();
        if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
            return Err(changed());
        }
        let count = fs::read_dir(&path)?.count();
        if count == 0 {
            // A clean-up that stopped halfway left the folder.
            fs::remove_dir(&path)?;
            continue;
        }
        let binary = path.join("slop");
        let exe = binary.symlink_metadata()?;
        if !exe.is_file()
            || exe.uid() != uid
            || exe.nlink() != 1
            || !matches!(exe.mode() & 0o777, 0o755 | 0o700)
            || count != 1
            || Digest::of(&binary)? != digest
        {
            return Err(changed());
        }
        if young(m.modified()?.elapsed().ok()) || pins.contains(&id) {
            kept += 1;
        } else {
            unused.push(path);
        }
    }
    for path in &unused {
        fs::remove_file(path.join("slop"))?;
        fs::remove_dir(path)?;
    }
    Ok((kept, unused.len()))
}
