use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "sweep"],
    flags: &[("kind", 1)],
}];

use crate::repo::{Error, Repo, Result, date, fail};

pub(crate) fn run(r: &mut Repo, scheduled: bool) -> Result<String> {
    if r.root.join("_system").read_dir().is_err() {
        return Ok("skipped: no access\n".into());
    }
    let tmp = tempfile::tempdir_in(&r.dir)?;
    r.index = Some(tmp.path().join("index"));
    r.git(&["read-tree", "HEAD"])?;
    r.git(&["add", "-A"])?;
    let count = |s: String| s.matches('\0').count();
    let deleted = count(r.git(&[
        "diff",
        "--cached",
        "--no-renames",
        "--name-only",
        "--diff-filter=D",
        "-z",
    ])?);
    let tracked = count(r.git(&["ls-files", "-z"])?).max(1);
    let tree = r.git(&["write-tree"])?;
    r.index = None;
    let guard = deleted > 25 || deleted * 100 / tracked > 5;
    let status = if guard {
        "skipped: deletion guard".to_owned()
    } else if tree == r.git(&["rev-parse", "HEAD^{tree}"])? {
        "no changes".into()
    } else {
        if r.output(&["diff", "--cached", "--quiet"])?.code != 0 {
            return Err(fail("staged work, snapshot held"));
        }
        r.safe_tree(tree.trim())?;
        let old = r.head()?;
        let msg = format!("Vault snapshot {}", date("+%F %H:%M")?);
        let next = r.git(&["commit-tree", tree.trim(), "-p", &old, "-m", &msg])?;
        r.git(&["update-ref", "HEAD", next.trim(), &old])?;
        r.git(&["read-tree", next.trim()])?;
        format!("committed {}", next.trim())
    };
    let bundle = crate::bundle::save(r)
        .map_err(|Error(code, msg)| Error(code, format!("{status}, bundle failed: {msg}")))?;
    let mut out = format!("{status}, {bundle}\n");
    if !guard && scheduled && r.mode == "git" && !r.git(&["remote"])?.is_empty() {
        out.push_str(&crate::sync::run(r)?)
    }
    Ok(out)
}
