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
use slop_core::{paths::Paths, release::Digest};
use std::{fs, io, path::Path, time::Duration};

fn retained(age: Option<Duration>, references: &[Option<bool>]) -> bool {
    age.is_none_or(|d| d < Duration::from_secs(86400))
        || references.is_empty()
        || references.iter().any(|v| *v != Some(false))
}

fn inventory(root: &Path, server: bool) -> io::Result<String> {
    let releases = root.join("releases");
    install::parents(&releases, false)?;
    let mut count = 0;
    if releases.try_exists()? {
        for entry in fs::read_dir(releases)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir()
                || Digest::try_from(entry.file_name().to_string_lossy().into_owned()).is_err()
            {
                return Err(io::Error::other("unknown release entry, kept all releases"));
            }
            let age = entry.metadata()?.modified()?.elapsed().ok();
            // The launch owner must provide a complete snapshot under the index lock.
            if retained(age, &[None]) {
                count += 1;
            }
        }
    }
    let source = if server {
        "role, rollback and running job"
    } else {
        "launch, paused session and scheduled unit"
    };
    Ok(format!(
        "kept {count} releases, {source} references unavailable, removed 0"
    ))
}

pub(crate) fn run(server: bool) -> io::Result<String> {
    if server {
        if !rustix::process::getuid().is_root() {
            return Err(io::Error::other("server cleanup requires root"));
        }
        inventory(Path::new("/opt/slop"), true)
    } else {
        collect(&config::home()?)
    }
}

#[test]
fn no_release_is_disposable_without_complete_evidence() {
    let old = Some(Duration::from_secs(86400));
    let unused = [Some(false); 5];
    assert!(!retained(old, &unused));
    assert!(retained(Some(Duration::from_secs(86399)), &unused));
    assert!(retained(None, &unused));
    assert!(retained(old, &[]));
    for index in 0..5 {
        for state in [Some(true), None] {
            let mut refs = unused;
            refs[index] = state;
            assert!(retained(old, &refs));
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let release = root.join("releases").join("a".repeat(64));
    fs::create_dir_all(&release).unwrap();
    for server in [false, true] {
        assert!(inventory(&root, server).unwrap().contains("kept 1"));
        assert!(release.is_dir());
    }
}

#[cfg(test)]
mod tests;

mod references;
#[cfg(test)]
use references::reference;

fn collect(home: &Path) -> io::Result<String> {
    use slop_core::lock::Lock;
    use std::os::unix::fs::MetadataExt;
    let paths = Paths::new(home)?;
    let root = paths.data();
    let releases = root.join("releases");
    install::parents(&releases, false)?;
    install::parents(&paths.state(), false)?;
    if !releases.try_exists()? || !paths.state().try_exists()? {
        return inventory(&root, false);
    }
    let _updates = Lock::acquire(&root.join("update.lock"))?;
    let _launches = Lock::acquire(&paths.state().join("launch-index.lock"))?;
    let Ok(pins) = references::read(home, &paths) else {
        return inventory(&root, false);
    };
    let mut unseen = pins.clone();
    let mut total = 0;
    let mut unused = vec![];
    for item in fs::read_dir(&releases)? {
        let item = item?;
        let path = item.path();
        let id = item
            .file_name()
            .into_string()
            .map_err(|_| io::Error::other("invalid release"))?;
        let digest = Digest::try_from(id.clone()).map_err(io::Error::other)?;
        let m = path.symlink_metadata()?;
        let uid = rustix::process::getuid().as_raw();
        if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
            return inventory(&root, false);
        }
        let binary = path.join("slop");
        let exe = binary.symlink_metadata()?;
        if !exe.is_file()
            || exe.uid() != uid
            || exe.nlink() != 1
            || exe.mode() & 0o777 != 0o755
            || fs::read_dir(&path)?.count() != 1
            || Digest::of(&binary)? != digest
        {
            return inventory(&root, false);
        }
        total += 1;
        unseen.remove(&id);
        if !retained(m.modified()?.elapsed().ok(), &[Some(pins.contains(&id))]) {
            unused.push((path, exe.dev(), exe.ino()));
        }
    }
    if !unseen.is_empty() || references::read(home, &paths).as_ref().ok() != Some(&pins) {
        return inventory(&root, false);
    }
    for (path, dev, ino) in &unused {
        let file = path.join("slop");
        let m = file.symlink_metadata()?;
        if (m.dev(), m.ino()) != (*dev, *ino) {
            return Err(io::Error::other("release changed during cleanup"));
        }
        fs::remove_file(file)?;
        fs::remove_dir(path)?;
    }
    Ok(format!(
        "kept {} releases, removed {}",
        total - unused.len(),
        unused.len()
    ))
}
