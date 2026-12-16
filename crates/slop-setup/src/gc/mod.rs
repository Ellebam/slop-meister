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
        inventory(&Paths::new(&config::home()?)?.data(), false)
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
