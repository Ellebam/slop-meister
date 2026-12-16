use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["spine", "timing"],
    flags: &[("since", 1), ("table", 0), ("live", 0)],
}];
use crate::{Result, arg, lock::Session, stage::Stage};
pub fn report(s: &Session, args: &clap::ArgMatches) -> Result<serde_json::Value> {
    let stages: Vec<Stage> = s.load("stages.json")?;
    let since = arg(args, "since")
        .map(|v| {
            v.parse::<i64>()
                .or_else(|_| crate::timestamp(v.parse().map_err(|_| "invalid --since")?))
        })
        .transpose()?
        .unwrap_or(0);
    let mut rows = Vec::new();
    for (i, step) in stages.iter().enumerate() {
        let next = stages.get(i + 1);
        if step.last_transition_at < since || next.is_none() && !args.get_flag("live") {
            continue;
        }
        let end = next.map_or_else(crate::now, |n| n.last_transition_at);
        rows.push(serde_json::json!({"stage":step.name,"round":step.round,"seconds":end.saturating_sub(step.last_transition_at).max(0)}));
    }
    if args.get_flag("table") {
        return Ok(serde_json::Value::String(
            rows.iter()
                .map(|r| {
                    format!(
                        "{}\t{}\t{}",
                        r["stage"].as_str().unwrap_or_default(),
                        r["round"],
                        r["seconds"]
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    Ok(rows.into())
}
