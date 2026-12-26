use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "sync"],
    flags: &[],
}];

use crate::repo::{Error, Repo, Result, fail};
const BRANCH: &str = "refs/heads/main";
fn remote(r: &Repo) -> Result<String> {
    let refs = r.git(&["ls-remote", "--heads", "origin", BRANCH])?;
    if refs.is_empty() {
        return Ok(String::new());
    }
    let (id, name) = refs
        .trim()
        .split_once('\t')
        .ok_or_else(|| fail("invalid remote head"))?;
    if name != BRANCH || !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(fail("invalid remote head"));
    }
    Ok(id.into())
}
pub(crate) fn run(r: &Repo) -> Result<String> {
    if r.git(&["remote"])?.trim() != "origin" || r.git(&["symbolic-ref", "HEAD"])?.trim() != BRANCH
    {
        return Err(fail("configure a single origin on main"));
    }
    let url = r.git(&["remote", "get-url", "--all", "origin"])?;
    if url.lines().count() != 1
        || url != r.git(&["remote", "get-url", "--push", "--all", "origin"])?
    {
        return Err(fail("ambiguous destination"));
    }
    let old = r.head()?;
    let other = remote(r)?;
    if other == old {
        return Ok("up to date\n".into());
    }
    let mut next = old.clone();
    if !other.is_empty() {
        r.git(&[
            "fetch",
            "-q",
            "--no-tags",
            "origin",
            "refs/heads/main:refs/remotes/origin/main",
        ])?;
        if r.git(&["rev-parse", "refs/remotes/origin/main"])?.trim() != other {
            return Err(fail("remote changed"));
        }
        let base = r.git(&["merge-base", &old, &other])?;
        if base.trim() == old {
            next = other.clone()
        } else if base.trim() != other {
            let merge = r.output(&["merge-tree", "--write-tree", "--name-only", &old, &other])?;
            let data = String::from_utf8_lossy(&merge.stdout);
            if merge.code != 0 {
                return Err(fail(&format!(
                    "merge held: {}",
                    data.lines()
                        .skip(1)
                        .take_while(|line| !line.is_empty())
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
            let tree = data
                .lines()
                .next()
                .ok_or_else(|| fail("missing merge tree"))?;
            next = r
                .git(&[
                    "commit-tree",
                    tree,
                    "-p",
                    &old,
                    "-p",
                    &other,
                    "-m",
                    "Merge mainframe notes",
                ])?
                .trim()
                .into();
        }
    }
    if r.head()? != old || remote(r)? != other {
        return Err(fail("head changed"));
    }
    if next != old {
        r.safe_tree(&next)?;
        r.git(&["read-tree", "-m", "-u", &old, &next])?;
        r.git(&["update-ref", BRANCH, &next, &old])?;
    }
    if next != other
        && let Err(Error(code, _)) = r.git(&[
            "push",
            "--no-force",
            "origin",
            "refs/heads/main:refs/heads/main",
        ])
        && remote(r)? != next
    {
        return Err(Error(code, "push unconfirmed, local history kept".into()));
    }
    Ok(format!("synced {next}\n"))
}
