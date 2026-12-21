use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["review", "council"],
    flags: &[
        ("prompt-file", 1),
        ("dir", 1),
        ("round", 1),
        ("skip", 1),
        ("advanced", 0),
    ],
}];
use crate::{
    Result, arg,
    lock::Session,
    profile::Choice,
    review::{models, runner},
};
pub fn run(s: &Session, args: &clap::ArgMatches) -> Result<serde_json::Value> {
    let round = arg(args, "round")
        .unwrap_or("1")
        .parse::<u32>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or("invalid council round")?;
    let mut prompt = crate::read(
        std::path::Path::new(arg(args, "prompt-file").ok_or("missing prompt file")?),
        false,
    )?;
    prompt.push_str(&format!("\nGrade council round {round}."));
    let tier = if args.get_flag("advanced") {
        "advanced"
    } else {
        "default"
    };
    let skip = arg(args, "skip").unwrap_or("");
    let cwd = arg(args, "dir")
        .map(std::path::Path::new)
        .unwrap_or(s.repo());
    if !cwd
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(s.repo())
    {
        return Err("foreign council workspace".into());
    }
    let mut selected = vec![];
    for (tool, m) in &s.settings.tier[tier] {
        if skip.split(',').any(|v| v == tool) {
            continue;
        }
        let choice = Choice {
            tool: tool.clone(),
            model: m.model.clone(),
            effort: m.effort.clone(),
            tier: tier.into(),
        };
        selected.push(models::select(s, &choice, None, None)?);
    }
    if selected.is_empty() {
        return Err("no council reviewers".into());
    }
    std::thread::scope(|scope| {
        let jobs: Vec<_> = selected
            .iter()
            .map(|choice| {
                scope.spawn(|| {
                    runner::execute(cwd, choice, &prompt, None, &[])
                        .map(|outcome| outcome.observation)
                        .map_err(|failure| failure.message)
                })
            })
            .collect();
        let mut grades = serde_json::Map::new();
        for (c, job) in selected.iter().zip(jobs) {
            grades.insert(
                c.tool.clone(),
                serde_json::json!(job.join().map_err(|_| "review interrupted")??),
            );
        }
        Ok(grades.into())
    })
}
