use slop_core::{Command, lock::Lock};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
};

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["cellar", "status"],
        flags: &[("porcelain", 0)],
    },
    Command {
        path: &["cellar", "log"],
        flags: &[],
    },
];

pub(crate) fn lock(dir: &Path) -> io::Result<Lock> {
    let coord = dir.join("slopmeister-coordination");
    for (path, forbidden) in [(dir, 0o022), (&coord, 0o077)] {
        if path == coord
            && let Err(e) = fs::DirBuilder::new().mode(0o700).create(path)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        let m = path.symlink_metadata()?;
        if !m.is_dir() || m.uid() != rustix::process::getuid().as_raw() {
            return Err(io::Error::other("unsafe mainframe lease directory"));
        }
        if m.mode() & forbidden != 0 {
            return Err(io::Error::other(if path == dir {
                "unsafe Git directory permissions, run chmod go-w on the external Git directory"
            } else {
                "mainframe coordination directory must be private"
            }));
        }
    }
    Lock::acquire(&coord.join("commit.lock"))
}

mod writer;
pub(crate) use writer::{install, run};
