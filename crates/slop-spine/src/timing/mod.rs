use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["spine", "timing"],
    flags: &[("cwd", 1), ("since", 1), ("table", 0), ("live", 0)],
}];
use crate::{Result, arg, lock::Session, stage::Stage};
fn compute(stages: &[Stage], since: i64, live: bool, now: i64) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for (i, step) in stages.iter().enumerate() {
        let next = stages.get(i + 1);
        if step.last_transition_at < since || (step.duration_s.is_none() && next.is_none() && !live)
        {
            continue;
        }
        let seconds = match step.duration_s {
            Some(duration) => i64::try_from(duration).unwrap_or(i64::MAX),
            None => {
                let end = next.map_or(now, |n| {
                    n.last_transition_at.saturating_sub(
                        i64::try_from(n.duration_s.unwrap_or(0)).unwrap_or(i64::MAX),
                    )
                });
                end.saturating_sub(step.last_transition_at).max(0)
            }
        };
        rows.push(serde_json::json!({"stage":step.name,"round":step.round,"seconds":seconds}));
    }
    rows
}

pub fn report(s: &Session, args: &clap::ArgMatches) -> Result<serde_json::Value> {
    let stages: Vec<Stage> = s.load("stages.json")?;
    let since = arg(args, "since")
        .map(|v| {
            v.parse::<i64>()
                .or_else(|_| crate::timestamp(v.parse().map_err(|_| "invalid --since")?))
        })
        .transpose()?
        .unwrap_or(0);
    let rows = compute(&stages, since, args.get_flag("live"), crate::now());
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

#[test]
fn review_duration_is_not_double_counted_in_preceding_stage() {
    let stages = vec![
        Stage {
            name: "proof".into(),
            round: 0,
            waiting_on: "gate".into(),
            last_transition_at: 100,
            source: "command".into(),
            ..Stage::default()
        },
        Stage {
            name: "support_review_failed".into(),
            round: 0,
            waiting_on: "worker".into(),
            last_transition_at: 190,
            source: "command".into(),
            duration_s: Some(60),
            ..Stage::default()
        },
    ];
    let rows = compute(&stages, 0, false, 250);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["stage"], "proof");
    assert_eq!(rows[0]["seconds"], 30);
    assert_eq!(rows[1]["stage"], "support_review_failed");
    assert_eq!(rows[1]["seconds"], 60);
}
