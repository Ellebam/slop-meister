use super::{Result, text, tool};
use crate::receive::{
    handle,
    snapshot::{STAGES, iso, now},
};
use serde_json::{Value, json};
use slop_core::api::process;
use std::{env, process::Command, time::Duration};

/// The agents Orca lists, each with the state Orca gives it, and the names of the working bots.
/// The answer also carries prompts and replies, so only these fields leave it.
pub(super) fn agents(trees: &[Value]) -> (Vec<Value>, Vec<&str>) {
    let mut agents = Vec::<Value>::new();
    let mut bots = Vec::new();
    for tree in trees {
        for agent in tree["agents"].as_array().into_iter().flatten() {
            let state = match text(&agent["state"]) {
                "working" => "working",
                "blocked" | "waiting" => "waiting",
                _ => "done",
            };
            if tree["botHome"] == true {
                if state == "working" {
                    bots.push(text(&tree["bot"]));
                }
                continue;
            }
            let live = agent["hasLivePty"] == true;
            let session = format!("orca_session_id:{}", text(&agent["orcaSessionId"]));
            // A live agent without an address yet counts under its session number.
            let address = match text(&agent["address"]) {
                "" if live => &session,
                address => address,
            };
            let chat = address.strip_prefix("orca_session_id:").is_some_and(|id| {
                id.len() == 36 && id.bytes().all(|b| b"0123456789abcdef-".contains(&b))
            });
            if (chat || live && handle(address)) && !agents.iter().any(|a| a["handle"] == address) {
                agents.push(json!({"handle":address,"worktreePath":tree["path"],"agent":agent["agentType"],"state":state}));
            }
        }
    }
    (agents, bots)
}

pub(super) fn orca(args: &[&str]) -> Result<Value> {
    let program = if cfg!(target_os = "macos") {
        "/Applications/Orca.app/Contents/Resources/bin/orca"
    } else {
        "/usr/bin/orca-ide"
    };
    let out = process::run(
        Command::new(program)
            .args(args)
            .arg("--json")
            .env_remove("ORCA_PAIRING_CODE")
            .env_remove("ORCA_ENVIRONMENT"),
        Duration::from_secs(10),
        8 * 1024 * 1024,
    )?;
    if out.code != 0 {
        return Err("orca".into());
    }
    let mut reply: Value = serde_json::from_slice(&out.stdout)?;
    if reply["ok"] != true || !reply["result"].is_object() {
        return Err("reply".into());
    }
    Ok(reply["result"].take())
}

#[derive(Default)]
pub(super) struct Inventory {
    progress: Value,
    history: Value,
    next_live: i64,
    next_history: i64,
}

fn timing(args: &[&str], limit: usize) -> Value {
    let Some(program) =
        env::var_os("IKARUS_SLOPMEISTER").filter(|p| std::path::Path::new(p).is_absolute())
    else {
        return Value::Null;
    };
    let Ok(out) = process::run(
        Command::new(program).arg("spine-timing").args(args),
        Duration::from_secs(5),
        limit,
    ) else {
        return Value::Null;
    };
    let rows = out
        .stdout
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .take(201)
        .map(serde_json::from_slice)
        .collect::<serde_json::Result<Vec<Value>>>();
    match rows {
        Ok(rows) if out.code == 0 && rows.len() <= 200 => Value::Array(rows),
        _ => Value::Null,
    }
}

impl Inventory {
    pub(super) fn read(&mut self) -> Value {
        let at = now();
        let mut inventory = json!({});
        std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for (field, args) in [
                ("worktrees", &["worktree", "ps", "--limit", "10000"][..]),
                (
                    "runs",
                    &["orchestration", "run-list", "--full", "--limit", "100"],
                ),
                (
                    "messages",
                    &["orchestration", "inbox", "--full", "--limit", "100"],
                ),
                ("bots", &["bot", "list"]),
            ] {
                jobs.push((field, scope.spawn(move || orca(args))));
            }
            let live =
                (at >= self.next_live).then(|| scope.spawn(|| timing(&["--live"], 256 * 1024)));
            let history = (at >= self.next_history).then(|| {
                scope.spawn(|| {
                    let since = iso(at - 48 * 3600000).unwrap_or_default();
                    timing(&["--since", &since], 1024 * 1024)
                })
            });
            for (field, job) in jobs {
                if let Ok(Ok(mut result)) = job.join() {
                    if result["truncated"] == true || !result["nextCursor"].is_null() {
                        inventory["truncated"] = true.into()
                    }
                    inventory[field] = result[field].take();
                }
            }
            if let Some(job) = live {
                self.progress = job.join().unwrap_or_default();
                self.next_live = at + 60000;
            }
            if let Some(job) = history {
                self.history = job.join().unwrap_or_default();
                self.next_history = at + 300000;
            }
        });
        inventory["progress"] = self.progress.clone();
        if env::var_os("IKARUS_SLOPMEISTER").is_some() {
            inventory["history"] = self.history.clone();
        }
        inventory
    }
}

pub(super) fn finished(input: &Value, sessions: &[Value], native: &Value) -> Value {
    if input.get("history").is_none() {
        return input["finished"].clone();
    }
    let unavailable = json!({"status":"unavailable"});
    let Some(rows) = input["history"].as_array() else {
        return unavailable;
    };
    if rows.len() > 200 || !input["worktrees"].is_array() || input["truncated"] == true {
        return unavailable;
    }
    let mut groups = std::collections::BTreeMap::new();
    for row in rows {
        let agent = tool(text(&row["tool"]));
        let name = text(&row["name"]);
        let id = text(&row["session"]);
        let (Some(start), Some(end), Some(stages)) = (
            row["start"].as_u64(),
            row["end"].as_u64(),
            row["stages"].as_object(),
        ) else {
            return unavailable;
        };
        if agent == "unknown" || id.is_empty() || start > end || !row["entered"].is_object() {
            return unavailable;
        }
        let key = (agent, name, if name.is_empty() { id } else { "" });
        let (task, finalized, active) = groups.entry(key).or_insert_with(|| {
            (
                json!({
                    "name":row["name"],"tool":agent,"project":row["repo"],"start":start,"end":end,
                    "seconds":0,"earlier":row["resumed"]==true
                }),
                false,
                false,
            )
        });
        if task["project"] != row["repo"] {
            task["project"] = Value::Null;
        }
        if start < task["start"].as_u64().unwrap_or_default() {
            task["start"] = start.into();
            task["earlier"] = (row["resumed"] == true).into()
        }
        task["end"] = end.max(task["end"].as_u64().unwrap_or_default()).into();
        let mut seconds = task["seconds"].as_u64().unwrap_or_default();
        for spent in stages.values() {
            if !spent.is_object() {
                return unavailable;
            }
            for k in ["model", "tool", "gate", "wait_process", "approval"] {
                if let Some(n) = spent.get(k) {
                    let Some(n) = n.as_u64() else {
                        return unavailable;
                    };
                    seconds = seconds.saturating_add(n);
                }
            }
        }
        task["seconds"] = seconds.into();
        *finalized |= row["entered"]["finalize"].is_u64();
        *active |= native.get(id).is_some()
            || sessions
                .iter()
                .any(|s| s["name"] == name && s["tool"] == agent);
    }
    let since = now() / 1000 - 26 * 3600;
    let mut tasks: Vec<_> = groups
        .into_values()
        .filter_map(|(task, done, active)| {
            (done && !active && task["end"].as_i64().is_some_and(|t| t >= since)).then_some(task)
        })
        .collect();
    tasks.sort_by_key(|t| t["end"].as_u64());
    json!({"status":"read","tasks":tasks})
}

pub(super) fn progress(sessions: &mut [Value], rows: &[Value]) {
    for r in rows.iter().take(200) {
        let agent = tool(text(&r["tool"]));
        if rows
            .iter()
            .take(200)
            .any(|other| other["tool"] == r["tool"] && other["name"] == r["name"] && other != r)
            || agent == "unknown"
            || r["state"] != "known"
            || !STAGES.split_whitespace().any(|stage| r["stage"] == stage)
        {
            continue;
        }
        let mut matched = sessions
            .iter_mut()
            .filter(|s| s["name"] == r["name"] && s["tool"] == agent && s["status"] != "orphaned");
        let Some(s) = matched.next() else { continue };
        if matched.next().is_some() {
            continue;
        }
        if s["stage"].is_null() {
            s["stage"] = r["stage"].clone();
            s["stepStartedAt"] = r["step_started_at"].clone();
            s["rounds"] = r["extra_rounds"].clone();
        }
        if s["stage"] == r["stage"] {
            for (key, field) in [
                ("startedAt", "started_at"),
                ("expectedFinishAt", "expected_finish_at"),
                ("estimateSessions", "estimate_sessions"),
                ("stepUsualSeconds", "step_usual_seconds"),
                ("stepUsualSessions", "step_usual_sessions"),
                ("manager", "manager"),
                ("managerHost", "manager_host"),
            ] {
                if s[key].is_null() || key == "startedAt" && r[field].is_u64() {
                    s[key] = r[field].clone()
                }
            }
        }
        if s["mode"] == "unknown" {
            s["mode"] = "spine".into()
        }
    }
}
pub(super) fn messages(node: &str, rows: &[Value]) -> Vec<Value> {
    let endpoint = |v: &Value| {
        format!(
            "{node}:{}",
            if handle(text(v)) { text(v) } else { "remote" }
        )
    };
    rows.iter().take(100).filter(|r|handle(text(&r["id"]))).map(|row|{
        let kind=match text(&row["type"]){
            "question"=>"request","launch"=>"launch","dispatch"|"dispatch-request"=>"dispatch","plan-answer"=>"plan answer",
            "pull-request"=>"pull request","finished"|"done"=>"finished",_=>"message"
        };
        json!({"id":endpoint(&row["id"]),"kind":kind,"sender":endpoint(&row["from_handle"]),"receiver":endpoint(&row["to_handle"]),
            "rawType":row["type"],"time":row["created_at"],"observedAt":iso(now())})
    }).collect()
}
