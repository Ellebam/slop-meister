use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["deliver"],
    flags: &[
        ("cwd", 1),
        ("push-only", 0),
        ("tag", 1),
        ("title", 1),
        ("body-file", 1),
        ("review-in-notes", 0),
    ],
}];
use crate::{Result, arg, candidate, lock::Session, read, receipt::Record, review, ship};
use regex::Regex;
use serde_json::{Value, json};
use std::{path::Path, sync::LazyLock};

static PRERELEASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^v?[0-9]+\.[0-9]+\.[0-9]+-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*$").unwrap()
});
mod github;

fn support_review(s: &Session) -> &'static str {
    if s.settings.end_review == "disabled" {
        "disabled"
    } else if s.settings.roles["support"].tool == s.settings.roles["worker"].tool {
        "same_tool"
    } else {
        "independent"
    }
}

fn records(s: &Session, id: &str) -> Result<()> {
    if s.settings.plan_required {
        review::require_plan(s)?;
    }
    if s.settings.end_review != "disabled" {
        review::require(s, "diff", id)?;
    }
    if s.settings.profile.security == "high" {
        review::require(s, "security", id)?;
    }
    for (kind, required) in [
        ("gate", true),
        ("bench", s.settings.profile.performance == "high"),
        ("tester", s.settings.profile.stability == "high"),
        (
            "recheck",
            s.settings.profile.stability == "high" && s.dir.join("needs-recheck.json").exists(),
        ),
    ] {
        let file = format!("{kind}.json");
        if required || s.dir.join(&file).symlink_metadata().is_ok() {
            s.load::<Record>(&file)?.check(s, kind, id)?;
        }
    }
    Ok(())
}
fn check(s: &Session, sha: &str) -> Result<(String, String)> {
    let target = ship::target(s, sha)?;
    let c = candidate::current(s).or_else(|_| candidate::verify(s, sha))?;
    if c.tree != s.git(&["rev-parse", "HEAD^{tree}"])? {
        return Err("commit the frozen tree first".into());
    }
    records(s, &c.id)?;
    Ok(target)
}
pub fn run(s: &Session, args: &clap::ArgMatches) -> Result<Value> {
    let only = args.get_flag("push-only");
    let tag = arg(args, "tag");
    let title = arg(args, "title");
    let body = arg(args, "body-file");
    let notes = args.get_flag("review-in-notes");
    if only && (title.is_some() || body.is_some() || notes)
        || !only && (tag.is_some() || title.is_none() || body.is_none())
    {
        return Err("PR requires --title and --body-file, tags require --push-only".into());
    }
    let sha = s.git(&["rev-parse", "HEAD"])?;
    let (branch, base) = check(s, &sha)?;
    let pr = if let (Some(t), Some(b)) = (title, body) {
        let body = read(Path::new(b), false)?;
        let pr = github::Request::new(s, &branch, &base, t, &body, notes)?;
        pr.current(s, &sha)?;
        Some(pr)
    } else {
        None
    };
    let mut tag_push = None;
    if let Some(t) = tag {
        if !PRERELEASE.is_match(t) {
            return Err("only prerelease tags allowed".into());
        }
        let name = format!("refs/tags/{t}");
        if s.git(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{name}^{{commit}}"),
        ])? != sha
        {
            return Err("tag not at HEAD".into());
        }
        let local = s.git(&["rev-parse", "--verify", "--end-of-options", &name])?;
        match ship::remote(s, &name)? {
            Some(old) if old != local => return Err("remote tag differs".into()),
            None => tag_push = Some((local, name)),
            _ => (),
        }
    }
    let name = format!("refs/heads/{branch}");
    let pushed = ship::remote(s, &name)?.as_ref() != Some(&sha);
    if pushed {
        ship::push(s, &sha, &name)?;
    }
    let mut result =
        json!({"sha":sha,"branch":branch,"pushed":pushed,"end_review":s.settings.end_review});
    result["support_review"] = json!(support_review(s));
    if let Some(t) = tag {
        result["tag"] = json!(t);
        result["tag_pushed"] = json!(tag_push.is_some());
        if let Some((local, r)) = tag_push {
            if check(s, &sha)? != (branch.clone(), base.clone()) {
                return Err("target changed".into());
            }
            ship::push(s, &local, &r)?;
        }
    }
    if let Some(pr) = pr {
        if check(s, &sha)? != (branch, base) {
            return Err("target changed".into());
        }
        pr.write(s, &sha, &mut result)?;
    }
    crate::stage::mark(s, "deliver", 0, "operator")?;
    Ok(result)
}
