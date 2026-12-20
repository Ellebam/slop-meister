use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["deliver"],
    flags: &[
        ("cwd", 1),
        ("push-only", 0),
        ("check", 0),
        ("diff-waiver", 1),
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
use review::members::Group;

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
    for (kind, required) in [
        ("gate", true),
        ("bench", s.settings.profile.performance == "high"),
        ("tester", s.settings.profile.stability == "high"),
        (
            "recheck",
            s.settings.profile.stability == "high" && s.dir.join("needs-recheck.json").exists(),
        ),
    ] {
        if !required
            && s.dir
                .join(format!("{kind}.json"))
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            continue;
        }
        Record::require(s,kind,id).map_err(|e| match kind {
            "tester"|"recheck" => format!("{e}, check slop spine explain for registered Runs and use slop spine receipt {kind} --run RUN"),
            _ => format!("{e}, run slop spine {kind}"),
        })?;
    }
    Ok(())
}
fn check(group: &Group, sha: &str, dry: bool, waiver: Option<u64>) -> Result<(String, String)> {
    let mut ids = Vec::new();
    let mut selected = None;
    for (index, s) in group.primary.members().enumerate() {
        let inspect = || {
            let head = s.git(&["rev-parse", "HEAD"])?;
            let target = ship::target(s, if index == group.current { sha } else { &head })?;
            let c = candidate::current(s).or_else(|_| candidate::verify(s, &head))?;
            if c.tree != s.git(&["rev-parse", "HEAD^{tree}"])? {
                return Err("commit the frozen tree first".to_owned());
            }
            Ok((target, c.id))
        };
        let (target, id) = inspect().map_err(|e| format!("{}: {e}", s.label()))?;
        if index == group.current {
            selected = Some(target);
        }
        ids.push(id);
    }
    let primary = &group.primary;
    if primary.settings.plan_required {
        review::require_plan(primary)?;
    }
    let id = primary.review_id(&ids[0])?;
    if let Some(number) = waiver {
        review::waiver::require(primary, number, &id, group.current, sha)?;
    } else if primary.settings.end_review != "disabled" {
        review::require(primary, "diff", &id)?;
    }
    if primary.settings.profile.security == "high" {
        review::require(primary, "security", &id)?;
    }
    for (s, id) in group.primary.members().zip(ids) {
        records(s, &id).map_err(|e| format!("{}: {e}", s.label()))?;
        if dry || !group.primary.companions.is_empty() {
            ship::workspace(s).map_err(|e| format!("{}: {e}", s.label()))?;
        }
    }
    selected.ok_or_else(|| "missing delivery member".into())
}
pub(crate) fn run(group: &Group, args: &clap::ArgMatches) -> Result<Value> {
    let s = group
        .primary
        .members()
        .nth(group.current)
        .ok_or("missing delivery member")?;
    let dry = args.get_flag("check");
    let waiver = arg(args, "diff-waiver")
        .map(|n| {
            n.parse::<u64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or("diff waiver requires a positive board number")
        })
        .transpose()?;
    let only = args.get_flag("push-only");
    let tag = arg(args, "tag");
    let title = arg(args, "title");
    let body = arg(args, "body-file");
    let notes = args.get_flag("review-in-notes");
    if dry && (only || title.is_some() || body.is_some() || notes || tag.is_some()) {
        return Err("use --check without push, tag or PR flags".into());
    }
    if only && (title.is_some() || body.is_some() || notes)
        || !dry && !only && (tag.is_some() || title.is_none() || body.is_none())
    {
        return Err("PR requires --title and --body-file, tags require --push-only".into());
    }
    let sha = s.git(&["rev-parse", "HEAD"])?;
    let _proof = group
        .primary
        .members()
        .map(crate::receipt::proof_guard)
        .collect::<Result<Vec<_>>>()?;
    let (branch, base) = check(group, &sha, dry, waiver)?;
    if dry {
        let flag = waiver
            .map(|n| format!(" --diff-waiver {n}"))
            .unwrap_or_default();
        let mut result = json!({"ready":true,"sha":sha,"branch":branch,"members":group.primary.companions.len()+1,
            "next":format!("In each ready workspace run slop deliver{flag} --push-only or slop deliver{flag} --title TITLE --body-file FILE")});
        if let Some(number) = waiver {
            result["diff_waiver"] = json!(number);
        }
        return Ok(result);
    }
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
    if let Some(number) = waiver {
        result["diff_waiver"] = json!(number);
    }
    result["support_review"] = json!(support_review(s));
    if let Some(t) = tag {
        result["tag"] = json!(t);
        result["tag_pushed"] = json!(tag_push.is_some());
        if let Some((local, r)) = tag_push {
            if check(group, &sha, false, waiver)? != (branch.clone(), base.clone()) {
                return Err("target changed".into());
            }
            ship::push(s, &local, &r)?;
        }
    }
    if let Some(pr) = pr {
        if check(group, &sha, false, waiver)? != (branch, base) {
            return Err("target changed".into());
        }
        pr.write(s, &sha, &mut result)?;
    }
    crate::stage::mark(s, "deliver", 0, "operator")?;
    Ok(result)
}
