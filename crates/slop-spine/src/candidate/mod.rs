use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["candidate", "freeze"],
        flags: &[("cwd", 1)],
    },
    Command {
        path: &["candidate", "status"],
        flags: &[("cwd", 1)],
    },
    Command {
        path: &["candidate", "verify-commit"],
        flags: &[("commit", 1), ("cwd", 1)],
    },
];
use crate::{Result, digest, lock::Session, ship};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Candidate {
    pub owner: String,
    pub base: String,
    pub tree: String,
    pub id: String,
}
fn snapshot(s: &Session, base: &str) -> Result<String> {
    if s.guided_claude
        && s.git(&["config", "--name-only", "--list"])?
            .lines()
            .any(|key| key.starts_with("filter."))
    {
        return Err("external Git filter in review workspace".into());
    }
    let index = if s.guided_claude {
        crate::review::private_dir(true)?
    } else {
        tempfile::tempdir_in(&s.dir).map_err(|e| e.to_string())?
    };
    let git = |args: &[&str]| {
        ship::output(
            s.git_command(s.repo())?
                .args(args)
                .env("GIT_INDEX_FILE", index.path().join("index")),
        )
    };
    git(&["read-tree", base])?;
    // A temporary index must inherit the launcher's hidden paths, not their delivered copies.
    let flags = s.git(&["ls-files", "-v", "-z"])?;
    let mut skip = vec!["update-index", "--skip-worktree", "--"];
    skip.extend(
        flags
            .split_terminator('\0')
            .filter_map(|line| line.strip_prefix("S ")),
    );
    if skip.len() > 3 {
        git(&skip)?;
    }
    git(&["add", "-A", "--", "."])?;
    git(&["write-tree"])
}
pub fn freeze(s: &Session) -> Result<Candidate> {
    let base = s.git(&["rev-parse", "HEAD"])?;
    let owner = s.binding();
    let tree = snapshot(s, &base)?;
    let id = digest(format!("{owner}:{base}:{tree}"));
    let c = Candidate {
        owner,
        base,
        tree,
        id,
    };
    let previous = s.dir.join("candidate.json");
    if previous.try_exists().map_err(|e| e.to_string())? {
        let old: Candidate = s.load("candidate.json")?;
        if old.id != c.id && s.dir.join("tester.json").exists() {
            s.save("needs-recheck.json", &c.id)?;
        }
    }
    s.save("candidate.json", &c)?;
    crate::stage::mark(s, "proof", 0, "gate")?;
    Ok(c)
}
pub fn current(s: &Session) -> Result<Candidate> {
    let c: Candidate = s.load("candidate.json")?;
    if c.owner != s.binding()
        || c.id != digest(format!("{}:{}:{}", c.owner, c.base, c.tree))
        || !oid(&c.base)
        || !oid(&c.tree)
        || s.git(&["rev-parse", "HEAD"])? != c.base
    {
        return Err("candidate changed or foreign".into());
    }
    if snapshot(s, &c.base)? != c.tree {
        if s.guided_claude {
            return Err("snapshot without system or global Git settings differs from the frozen candidate. Check for file changes, filters, attributes and line endings".into());
        }
        return Err("candidate changed or foreign".into());
    }
    Ok(c)
}
pub fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|c| c.is_ascii_hexdigit())
}
pub fn verify(s: &Session, commit: &str) -> Result<Candidate> {
    let c: Candidate = s.load("candidate.json")?;
    if !oid(commit)
        || !oid(&c.base)
        || c.id != digest(format!("{}:{}:{}", c.owner, c.base, c.tree))
        || c.owner != s.binding()
        || s.git(&["rev-parse", "HEAD"])? != commit
        || s.git(&["rev-list", "--parents", "-1", commit])? != format!("{commit} {}", c.base)
        || s.git(&["rev-parse", &format!("{commit}^{{tree}}")])? != c.tree
        || snapshot(s, commit)? != c.tree
    {
        return Err("commit does not match frozen candidate".into());
    }
    Ok(c)
}
pub fn checkout(s: &Session, c: &Candidate, dest: &Path) -> Result<()> {
    let absolute = s.repo().to_str().ok_or("invalid path")?;
    let dir = dest.to_str().ok_or("invalid path")?;
    s.git(&[
        "clone",
        "--quiet",
        "--no-local",
        "--no-checkout",
        "--",
        absolute,
        dir,
    ])?;
    ship::output(
        s.git_command(dest)?
            .args(["checkout", "--quiet", "--detach", &c.base]),
    )?;
    if s.git(&["rev-parse", "HEAD^{tree}"])? != c.tree {
        let git = s.git(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "objects",
        ])?;
        let run = |args: &[&str]| {
            ship::output(
                s.git_command(dest)?
                    .args(args)
                    .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &git),
            )
        };
        run(&["read-tree", "--reset", "-u", &c.tree])?;
        run(&["repack", "-a", "-d"])?;
    }
    if let Some(allocation) = &s.launch.allocation {
        use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt};
        const SLOT: &str = ".slot.env";
        const MAX_SLOT_BYTES: usize = 65536;
        if allocation != SLOT {
            return Err("unknown slot allocation".into());
        }
        let contents =
            crate::read(&s.repo().join(SLOT), true).map_err(|_| "unsafe slot allocation")?;
        if contents.is_empty() || contents.len() > MAX_SLOT_BYTES {
            return Err("unsafe slot allocation".into());
        }
        // Never follow or overwrite a path supplied by the frozen tree.
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(dest.join(SLOT))
            .and_then(|mut file| file.write_all(contents.as_bytes()))
            .map_err(|_| "cannot stage slot allocation")?;
    }
    Ok(())
}
