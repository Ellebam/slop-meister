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
pub fn id(owner: &str, base: &str, tree: &str) -> String {
    digest(format!("{owner}:{base}:{tree}"))
}
fn snapshot(s: &Session, base: &str) -> Result<String> {
    let index = tempfile::tempdir_in(&s.dir).map_err(|e| e.to_string())?;
    let git = |args: &[&str]| {
        ship::output(
            ship::child(s.repo(), "git")?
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
    let id = id(&owner, &base, &tree);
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
    if s.launch.directory {
        return Err("directory session has no Git repository".into());
    }
    let c: Candidate = s.load("candidate.json")?;
    if c.owner != s.binding()
        || c.id != id(&c.owner, &c.base, &c.tree)
        || !oid(&c.base)
        || !oid(&c.tree)
        || s.git(&["rev-parse", "HEAD"])? != c.base
        || snapshot(s, &c.base)? != c.tree
    {
        return Err("candidate changed or foreign".into());
    }
    Ok(c)
}
pub fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|c| c.is_ascii_hexdigit())
}
pub fn verify(s: &Session, commit: &str) -> Result<Candidate> {
    if s.launch.directory {
        return Err("directory session has no Git repository".into());
    }
    let c: Candidate = s.load("candidate.json")?;
    if !oid(commit)
        || !oid(&c.base)
        || c.id != id(&c.owner, &c.base, &c.tree)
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
    let objects = s.git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "objects",
    ])?;
    // A source that may lack history keeps the full transport. A shared clone loses a shallow
    // worktree's boundary and hides the objects a partial clone lacks, so a gate could pass falsely.
    let store = Path::new(&objects);
    let incomplete = s.git(&["rev-parse", "--is-shallow-repository"])? == "true"
        || store.join("info/alternates").exists()
        || std::fs::read_dir(store.join("pack")).map_or(true, |packs| {
            packs
                .flatten()
                .any(|p| p.path().extension().is_some_and(|e| e == "promisor"))
        });
    // Hard links would let a write in the copy damage the source, so borrow its objects instead.
    let mode = if incomplete { "--no-local" } else { "--shared" };
    // A clone offers the source's local branches, which can be old or unpublished, so they go to
    // another remote and `origin` gets the remote branches. The settings cover a later fetch too.
    let refs = "remote.origin.fetch=+refs/remotes/origin/*:refs/remotes/origin/*";
    let local = &refs.replace("origin.", "local.");
    let url = &format!("remote.origin.url={absolute}");
    let follow = "remote.origin.followRemoteHEAD=never";
    let start = &["clone", "--quiet", mode, "--no-checkout", "--origin=local"];
    let end = &["-c", refs, "-c", url, "-c", follow, "--", absolute, dir];
    let copy = |more: &[&str]| ship::git(s.repo(), &[start, more, end].concat());
    // A partial clone can lack files of remote branches. Without those branches a check that needs
    // one stops, and every other check still runs.
    copy(&["-c", local]).or_else(|e| if incomplete { copy(&[]) } else { Err(e) })?;
    ship::git(dest, &["remote", "remove", "local"])?;
    // Checks find the default branch by this name. The clone brought only its commit.
    let head = "refs/remotes/origin/HEAD";
    if let Ok(name) = s.git(&["symbolic-ref", "--quiet", head])
        && name.starts_with("refs/remotes/origin/")
    {
        ship::git(dest, &["symbolic-ref", head, &name])?;
    }
    ship::git(dest, &["checkout", "--quiet", "--detach", &c.base])?;
    if s.git(&["rev-parse", "HEAD^{tree}"])? != c.tree {
        // A copy of a shallow source does not borrow objects yet, and lacks uncommitted ones.
        std::fs::write(dest.join(".git/objects/info/alternates"), objects + "\n")
            .map_err(|e| e.to_string())?;
        ship::git(dest, &["read-tree", "--reset", "-u", &c.tree])?;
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
