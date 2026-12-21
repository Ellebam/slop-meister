use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["review", "run"],
    flags: &[
        ("direction", 1),
        ("candidate", 1),
        ("read-dir", 1),
        ("mode", 1),
        ("cwd", 1),
        ("prompt", 1),
        ("prompt-file", 1),
        ("guide", 1),
        ("effort", 1),
        ("model", 1),
    ],
}];
mod evidence;
pub(crate) mod members;
pub(crate) mod models;
pub(crate) mod runner;
use crate::{Result, arg, candidate, digest, lock::Session, read};
use members::Group;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::Path;

fn plan(s: &Session) -> Result<String> {
    let text = read(&s.repo().join(format!("{}-NOTES.md", s.launch.task)), false)?;
    let mut parts = text.split("\n## Plan\n");
    parts.next();
    let body = parts
        .next()
        .ok_or("missing plan")?
        .split("\n## ")
        .next()
        .unwrap_or("")
        .trim();
    if body.is_empty() || parts.next().is_some() {
        return Err("empty or ambiguous plan".into());
    }
    Ok(body.into())
}
fn snapshot(s: &Session, mode: &str) -> Result<candidate::Candidate> {
    candidate::current(s).or_else(|e| {
        if mode == "diff" || (mode == "end" && s.launch.commit == "deny") {
            candidate::verify(s, &s.git(&["rev-parse", "HEAD"])?)
        } else {
            Err(e)
        }
    })
}
fn subject(s: &Session, mode: &str) -> Result<String> {
    if mode == "plan" {
        Ok(digest(plan(s)?))
    } else {
        s.review_id(&snapshot(s, mode)?.id)
    }
}
pub(crate) fn run(group: &Group, args: &clap::ArgMatches) -> Result<serde_json::Value> {
    if group.current != 0 {
        return Err("run the combined review in the primary workspace".into());
    }
    let s = &group.primary;
    let mode = arg(args, "mode").ok_or("missing review mode")?;
    let role = match mode {
        "end" => "end_reviewer",
        "diff" | "plan" | "security" => "support",
        _ => return Err("unknown review mode".into()),
    };
    let choice = s.settings.roles.get(role).ok_or("end reviewer disabled")?;
    let worker = &s.settings.roles["worker"].tool;
    let requested;
    let choice = match arg(args, "direction") {
        None => choice,
        Some(pair) if pair == format!("{worker}-to-{}", choice.tool) => choice,
        Some(pair) if mode == "end" && pair == format!("{worker}-to-agy") => {
            let model = s.settings.tier["default"]
                .get("agy")
                .ok_or("missing agy tier")?;
            requested = crate::profile::Choice {
                tool: "agy".into(),
                tier: "default".into(),
                model: model.model.clone(),
                effort: model.effort.clone(),
            };
            &requested
        }
        _ => return Err("direction differs from pinned review route".into()),
    };
    let tool = &choice.tool;
    let id = subject(s, mode)?;
    if let Some(requested) = arg(args, "candidate")
        && requested != id
        && (mode == "plan" || requested != snapshot(s, mode)?.id)
    {
        return Err("candidate differs".into());
    }
    let selected = models::select(s, choice, arg(args, "model"), arg(args, "effort"))?;
    let mut prompt = match (arg(args, "prompt-file"), arg(args, "prompt")) {
        (Some(path), None) => read(Path::new(path), false)?,
        (None, Some(text)) => text.to_string(),
        _ => return Err("supply one review prompt".into()),
    };
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let original = s.git(&["rev-parse", "HEAD"])?;
    let mut required = BTreeSet::new();
    let cwd = if mode == "plan" {
        prompt.push_str(&format!("\nPlan:\n{}", plan(s)?));
        s.repo()
    } else {
        let mut c = snapshot(s, mode)?;
        // A verified commit has the frozen tree but a new base for the clean checkout.
        c.base.clone_from(&original);
        candidate::checkout(s, &c, scratch.path())?;
        if mode == "diff" {
            if let Some(path) = arg(args, "guide") {
                let guide = read(Path::new(path), false)?;
                for line in guide.lines() {
                    if let Some(heading) = line.trim().strip_prefix("### Scenario ") {
                        let (id, _) = heading.split_once(':').ok_or("missing scenario title")?;
                        let id = id.split_whitespace().collect::<Vec<_>>().join(" ");
                        if id.is_empty() || !required.insert(id) {
                            return Err("empty or duplicate scenario ID in guide".into());
                        }
                    }
                }
                if required.is_empty() && s.settings.profile.stability != "low" {
                    return Err("diff guide needs at least one named scenario".into());
                }
                prompt.push_str(&format!("\nGuide:\n{guide}"));
            } else if s.settings.profile.stability != "low" {
                return Err("diff requires guide".into());
            }
            if s.settings.profile.performance == "high" {
                let b: crate::receipt::Record = s.load("bench.json")?;
                b.check(s, "bench", &c.id)?;
                prompt.push_str(&format!(
                    "\nCheck performance against benchmark digest {}.",
                    b.output
                ));
            }
        }
        scratch.path()
    };
    let mut directories = Vec::new();
    for dir in args.get_many::<String>("read-dir").into_iter().flatten() {
        let path = Path::new(dir)
            .canonicalize()
            .map_err(|_| "missing read directory")?;
        if !path.is_dir() || !path.starts_with(s.repo()) {
            return Err("foreign read directory".into());
        }
        directories.push(path);
    }
    let members = s.bindings(mode)?;
    let copies = s.copies(mode, &members, &mut prompt, &mut directories)?;
    let status = || {
        std::iter::once(cwd)
            .chain(copies.iter().map(|d| d.path()))
            .map(|path| crate::ship::git(path, &["status", "--porcelain"]))
            .collect::<Result<Vec<_>>>()
    };
    let before = status()?;
    let observed = runner::execute(cwd, &selected, &prompt, Some(s), &directories)?;
    group.verify()?;
    if before != status()?
        || s.bindings(mode)? != members
        || subject(s, mode)? != id
        || s.git(&["rev-parse", "HEAD"])? != original
    {
        return Err("review subject changed".into());
    }
    crate::stage::mark(
        s,
        match mode {
            "plan" => "plan_review",
            "diff" => "support_review",
            "security" => "security_review",
            _ => "end_review",
        },
        0,
        "worker",
    )?;
    let tests = observed.evidence.tests(required);
    let mut result = json!(observed);
    result["reviewer_passed"] = result["passed"].take();
    result.as_object_mut().unwrap().remove("passed");
    result["tests"] = json!(tests);
    result["subject"] = json!(id);
    result["members"] = json!(members);
    result["head"] = json!(original);
    result["mode"] = json!(mode);
    result["tool"] = json!(tool);
    Ok(result)
}
