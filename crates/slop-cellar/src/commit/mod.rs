use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "commit"],
    flags: &[],
}];

use crate::repo::{Repo, Result, fail, usage};
use std::path::{Component, Path};

pub(crate) fn validate(r: &Repo, names: &[&str]) -> Result<()> {
    if names.is_empty() {
        return Err(usage());
    }
    for name in names {
        if name.is_empty() || name.chars().any(char::is_control) || name.ends_with('/') {
            return Err(usage());
        }
        let mut path = r.root.clone();
        for part in Path::new(name).components() {
            let Component::Normal(value) = part else {
                return Err(usage());
            };
            path.push(value);
            if crate::repo::reserved(value) || path.is_symlink() {
                return Err(usage());
            }
        }
        if path.is_dir() {
            return Err(usage());
        }
        // Git treats even a deleted directory as a recursive pathspec.
        let tracked = r.git(&["ls-files", "-z", "--", name])?;
        if tracked.split_terminator('\0').any(|p| p != *name) {
            return Err(usage());
        }
    }
    Ok(())
}

pub(crate) fn named(r: &mut Repo, msg: &str, names: &[&str]) -> Result<String> {
    if msg.trim().is_empty() || msg.chars().any(char::is_control) {
        return Err(usage());
    }
    validate(r, names)?;
    r.git(&[&["add", "--"][..], names].concat())?;
    if r.output(&[&["diff", "--cached", "--quiet", "--"][..], names].concat())?
        .code
        == 0
    {
        return Err(fail("nothing to commit"));
    }
    r.git(&[&["commit", "-q", "-m", msg, "--"][..], names].concat())?;
    receipt(r)
}
pub(crate) fn receipt(r: &Repo) -> Result<String> {
    let id = r.head()?;
    if r.mode == "drive"
        && let Err(e) = crate::drive::publish(r)
    {
        return Err(crate::repo::Error(
            e.0,
            format!("committed {id}, listing failed: {}", e.1),
        ));
    }
    Ok(format!("committed {id}\n"))
}
