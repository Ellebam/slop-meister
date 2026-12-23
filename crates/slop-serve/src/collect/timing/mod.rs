mod history;
#[cfg(test)]
mod tests;

use super::{Result, native, source, text};
use crate::receive::snapshot::{millis, now};
use history::Task;
use regex::Regex;
use serde_json::{Value, json};
use slop_transcripts::reader::timing::{STAGES, Timing};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn patterns(path: &Path) -> Option<Regex> {
    let source = String::from_utf8(native::small(path, 65536, true).ok()?).ok()?;
    let rules = source
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .map(|s| format!("(?:{s})"))
        .collect::<Vec<_>>();
    if rules.is_empty() {
        return None;
    }
    Regex::new(&format!("(?i){}", rules.join("|"))).ok()
}

fn label<'a>(rules: Option<&Regex>, name: &'a str) -> Option<&'a str> {
    (name.len() <= 128
        && name.as_bytes().first()?.is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        && !rules?.is_match(name))
    .then_some(name)
}

fn name(path: &Path) -> &str {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
}

fn history(task: &Task, rules: Option<&Regex>, since: i64) -> Value {
    let t = &task.times;
    let mut entered = t.entered.clone();
    // Only the removal of the workspace by its worker proves a harvest. A merge or a stop does not.
    if !task.removed {
        entered.remove("finalize");
    }
    let repo = t
        .workspace
        .parent()
        .filter(|p| p.ends_with(".worktrees"))
        .and_then(Path::parent)
        .map(name)
        .unwrap_or("");
    let stages = t
        .working
        .iter()
        .map(|(key, n)| (*key, json!({"model":n})))
        .collect::<BTreeMap<_, _>>();
    json!({"tool":task.tool,"session":task.session,"name":label(rules,name(&t.workspace)),
        "repo":label(rules,repo),"start":t.start,"end":t.end,"entered":entered,"stages":stages,
        "resumed":t.resumed || t.start<since})
}

fn median(values: &mut [i64]) -> Option<i64> {
    values.sort_unstable();
    let n = values.len();
    Some((values.get(n / 2)? + values[(n - 1) / 2]) / 2)
}

fn estimates(
    row: &mut Value,
    current: &Timing,
    plot: &str,
    tasks: &[Task],
    active: &BTreeSet<&Path>,
) {
    let stage = current.stage();
    let start = current.entered[stage];
    let mut finish = Vec::new();
    let mut duration = Vec::new();
    if plot.is_empty() {
        return;
    }
    let prefix = format!("{plot}-");
    for task in tasks {
        let t = &task.times;
        if active.contains(t.workspace.as_path()) || !name(&t.workspace).starts_with(&prefix) {
            continue;
        }
        let (Some(&ready), Some(&at)) = (t.entered.get("accept"), t.entered.get(stage)) else {
            continue;
        };
        if ready > at && !matches!(stage, "accept" | "finalize") {
            finish.push(ready - at)
        }
        if let Some(next) = STAGES
            .iter()
            .filter_map(|s| t.entered.get(s))
            .find(|&&n| n > at)
        {
            duration.push(next - at);
        }
    }
    row["expected_finish_at"] = json!(median(&mut finish).map(|d| start + d));
    row["estimate_sessions"] = finish.len().into();
    row["step_usual_seconds"] = json!(median(&mut duration));
    row["step_usual_sessions"] = duration.len().into();
}

fn live(
    home: &Path,
    terminals: &[Value],
    tasks: &[Task],
    rules: Option<&Regex>,
) -> Result<Vec<Value>> {
    if terminals.len() > 200 {
        return Err("inventory limit".into());
    }
    let mut active = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for terminal in terminals {
        if terminal["orphaned"] == true || terminal["connected"] == false {
            continue;
        }
        let path = Path::new(text(&terminal["worktreePath"]));
        if !path.starts_with(home) || path.canonicalize().ok().as_deref() != Some(path) {
            continue;
        }
        active.insert(path);
        let agent = match text(&terminal["agentIdentity"]) {
            "antigravity" => "agy",
            agent @ ("agy" | "codex" | "claude") => agent,
            _ => continue,
        };
        seen.insert((agent, path));
    }
    let mut rows = Vec::new();
    for (tool, path) in seen {
        let mut row = json!({"tool":tool,"name":label(rules,name(path)),"state":"unknown"});
        if let Ok(binding) = native::binding(home, path)
            && binding["tool"] == tool
            && let Some(task) = tasks.iter().find(|t| {
                t.session == binding["session_id"] && t.tool == tool && t.times.workspace == path
            })
        {
            let t = &task.times;
            let mut meta = json!({});
            let _ = native::metadata(home, path, &mut meta);
            let plot = text(&meta["plot"]);
            let stage = t.stage();
            row["state"] = "known".into();
            row["stage"] = stage.into();
            row["started_at"] = t.start.into();
            row["step_started_at"] = t.entered[stage].into();
            row["extra_rounds"] = t.rounds.into();
            for (key, field) in [
                ("plot", "plot"),
                ("manager", "manager"),
                ("manager_host", "managerHost"),
            ] {
                row[key] = json!(label(rules, text(&meta[field])));
            }
            estimates(&mut row, t, plot, tasks, &active);
        }
        rows.push(row);
    }
    Ok(rows)
}

pub(crate) fn run(args: &clap::ArgMatches) -> Result<()> {
    let home = PathBuf::from(env::var_os("HOME").ok_or("home")?);
    if !home.is_absolute() || home.canonicalize()? != home {
        return Err("home".into());
    }
    let path = env::var_os("SLOPMEISTER_PRIVATE_PATTERNS")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config/slopmeister/private-patterns"));
    let rules = patterns(&path);
    // The live call answers a person. The history reads every log since a time, and its callers stop it after 20 seconds.
    let seconds = if args.get_flag("live") { 4 } else { 15 };
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let (rows, limit) = match (args.get_flag("live"), args.get_one::<String>("since")) {
        (true, None) => {
            let inv = source::orca(&["terminal", "list"], Duration::from_secs(10))?;
            if inv["truncated"] == true || !inv["nextCursor"].is_null() {
                return Err("incomplete".into());
            }
            let terminals = inv["terminals"].as_array().ok_or("terminals")?;
            // A sample of the last month is enough for the estimates.
            let since = now() / 1000 - 30 * 86400;
            let (tasks, _) = history::tasks(&home, since, deadline, 128 * 1024 * 1024)?;
            (live(&home, terminals, &tasks, rules.as_ref())?, 256 * 1024)
        }
        (false, Some(s)) => {
            let since = millis(&json!(s)).ok_or("since")? / 1000;
            let Ok((tasks, true)) = history::tasks(&home, since, deadline, u64::MAX) else {
                eprintln!("Session history incomplete. A file was not read in time or at all.");
                return Err("incomplete".into());
            };
            (
                tasks
                    .iter()
                    .map(|t| history(t, rules.as_ref(), since))
                    .collect(),
                1024 * 1024,
            )
        }
        _ => return Err("expected --live or --since".into()),
    };
    let mut output = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut output, &row)?;
        output.push(b'\n');
        if output.len() > limit {
            return Err("size".into());
        }
    }
    std::io::stdout().lock().write_all(&output)?;
    Ok(())
}
