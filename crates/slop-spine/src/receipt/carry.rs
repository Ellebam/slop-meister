use super::Record;
use crate::{Result, candidate, gate::sanitize, lock::Session, ship};

/// The gate record counts for the frozen version `id`, or for an earlier version of this branch when
/// only clean merges of the default branch `base` came after it. Answers what the record proves.
pub(crate) fn gate(s: &Session, id: &str, base: &str) -> Result<String> {
    let r: Record = s.load("gate.json")?;
    if r.candidate == id {
        r.check(s, "gate", id)?;
        return Ok("passed".into());
    }
    let foreign = |why: String| format!("foreign gate record, {why}");
    if r.owner != s.binding() || r.run != s.launch.run {
        return Err(foreign(
            "it belongs to another session, folder or profile".into(),
        ));
    }
    r.check(s, "gate", &r.candidate)?;
    merges(s, &r, base).map_err(foreign)?;
    Ok(format!("passed before the merge of {base}"))
}

/// Reads the objects that a push sends, never their local replacements.
fn git(s: &Session, args: &[&str]) -> Result<String> {
    s.git(&[&["--no-replace-objects"], args].concat())
}

fn paths(s: &Session, from: &str, to: &str) -> Result<Vec<String>> {
    // Without rename detection a renamed file counts under both names.
    let args = "diff-tree -r -z --no-renames --ignore-submodules=none --name-only";
    let args: Vec<_> = args.split(' ').chain([from, to]).collect();
    let list = git(s, &args)?;
    Ok(list.split_terminator('\0').map(Into::into).collect())
}

fn merges(s: &Session, r: &Record, base: &str) -> Result<()> {
    let live = ship::remote(s, &format!("refs/heads/{base}"))?.ok_or("missing default branch")?;
    let name = format!("refs/remotes/origin/{base}^{{commit}}");
    let fetched = git(s, &["rev-parse", "--verify", "-q", &name])
        .map_err(|_| format!("origin/{base} is not fetched"))?;
    let mut newest = Some(fetched);
    let mut at = git(s, &["rev-parse", "HEAD"])?;
    loop {
        let tree = git(s, &["rev-parse", &format!("{at}^{{tree}}")])?;
        let line = git(s, &["rev-list", "--parents", "-1", &at])?;
        let parents: Vec<_> = line.split(' ').skip(1).collect();
        // The record names its version by a digest, so a commit proves by itself that it is the tested one.
        // A version that was frozen before its commit names the parent.
        let tested = |start: &str| candidate::id(&r.owner, start, &tree) == r.candidate;
        if tested(&at) || matches!(parents[..], [parent] if tested(parent)) {
            return match newest {
                Some(_) => Err(format!("no merge of {base} came after the tested version")),
                None => Ok(()),
            };
        }
        let commit = &at[..12];
        let [ours, theirs] = parents[..] else {
            return Err(format!(
                "{commit} is no merge of {base} and came after the tested version, or the branch was rewritten"
            ));
        };
        if newest.take().is_some_and(|id| id != theirs) {
            return Err(format!(
                "{commit} does not merge the newest fetched origin/{base}"
            ));
        }
        clean(s, base, &live, ours, theirs, &tree).map_err(|e| format!("merge {commit}: {e}"))?;
        at = ours.into();
    }
}

fn clean(s: &Session, base: &str, live: &str, ours: &str, theirs: &str, tree: &str) -> Result<()> {
    let fork = git(s, &["merge-base", "--all", ours, theirs])?;
    if !candidate::oid(&fork) {
        return Err("its two sides have more than one common start".into());
    }
    let line = git(
        s,
        &["rev-list", "--first-parent", live, &format!("^{fork}")],
    )?;
    if !line.lines().any(|id| id == theirs) {
        return Err(format!("it brings in a commit that is not on {base}"));
    }
    // Every earlier merge passed this check too, so our side still lists the files of the tested version.
    let own = paths(s, &fork, ours)?;
    if let Some(path) = paths(s, &fork, theirs)?.iter().find(|p| own.contains(p)) {
        let path = sanitize(path);
        return Err(format!("{base} and the branch both changed {path}"));
    }
    // Settings can let Git move a new file into a renamed folder, or leave it behind, without a word.
    // That is a conflict here.
    let set = "-c merge.renames=true -c merge.directoryRenames=conflict merge-tree --write-tree";
    let args: Vec<_> = set.split(' ').chain([ours, theirs]).collect();
    let made = git(s, &args).map_err(|_| "Git cannot make it without a conflict")?;
    if made != tree {
        return Err("it holds a change that Git does not make by itself".into());
    }
    Ok(())
}
