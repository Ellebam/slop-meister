use super::{Result, native, text, tool};
use crate::receive::{
    handle,
    snapshot::{STAGES, iso, now, rank},
};
use serde_json::{Value, json};
use slop_core::api::process;
use std::{
    env,
    ffi::{OsStr, OsString},
    path::Path,
    process::Command,
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The agents Orca lists, each with the state Orca gives it, and the names of the working bots.
/// The answer also carries prompts and replies, so only these fields leave it.
pub(super) fn agents(trees: &[Value]) -> (Vec<Value>, Vec<&str>) {
    let mut agents = Vec::<Value>::new();
    let mut bots = Vec::new();
    for tree in trees {
        // Orca gives an empty branch when a folder has none.
        let branch = tree["branch"]
            .as_str()
            .map(|b| b.strip_prefix("refs/heads/").unwrap_or(b));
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
                agents.push(json!({"handle":address,"worktreePath":tree["path"],"agent":agent["agentType"],"state":state,"branch":branch}));
            }
        }
    }
    (agents, bots)
}

/// Runs one Orca command. Orca prints its answer also when it refuses, and the error is then its code.
pub(super) fn orca(args: &[&str], timeout: Duration) -> Result<Value> {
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
            .env_remove("ORCA_ENVIRONMENT")
            .env_remove("CREDENTIALS_DIRECTORY"),
        timeout,
        8 * 1024 * 1024,
    )?;
    let mut reply: Value = serde_json::from_slice(&out.stdout)?;
    if out.code != 0 || reply["ok"] != true || !reply["result"].is_object() {
        return Err(text(&reply["error"]["code"]).into());
    }
    Ok(reply["result"].take())
}

/// How long a failed reading keeps the last good one.
const KEEP: i64 = 300000;

/// The agents of a host that is really gone leave the scene sooner.
const KEEP_AGENTS: i64 = 90000;

/// How long a pass waits for a reading that Orca answers slowly. A waiting prompt must not wait for it.
const PATIENCE: Duration = Duration::from_secs(1);

/// Each field of the inventory and the Orca command that gives it.
const FIELDS: [(&str, &[&str]); 4] = [
    ("worktrees", &["worktree", "ps", "--limit", "10000"]),
    (
        "runs",
        &["orchestration", "run-list", "--full", "--limit", "100"],
    ),
    (
        "messages",
        &["orchestration", "inbox", "--full", "--limit", "100"],
    ),
    ("bots", &["bot", "list"]),
];

/// One Orca reading. A slow one goes on in the background, and the last answer counts until it ends.
#[derive(Default)]
struct Reading {
    job: Option<JoinHandle<Option<Value>>>,
    last: Option<(i64, Value)>,
}

#[derive(Default)]
pub(super) struct Inventory {
    readings: [Reading; FIELDS.len()],
    started: bool,
    history: Option<(i64, Value)>,
    timing: Option<JoinHandle<Value>>,
    next: i64,
    asking: Option<JoinHandle<Vec<Value>>>,
    reviews: Vec<Value>,
    review: i64,
}

/// The program that reads the session records and the decision board for the collector.
fn program() -> Option<OsString> {
    env::var_os("IKARUS_SLOPMEISTER").filter(|p| Path::new(p).is_absolute())
}

/// How long the board rests between two readings of the questions for one more review.
const REVIEWS: i64 = 15000;

/// The agents that asked for one more review on the decision board and have no answer yet.
/// When the board does not answer, `before` still counts. Nothing else of a question leaves this function.
fn reviews(
    program: &OsStr,
    home: &Path,
    trees: &[Value],
    runs: &[Value],
    before: &[Value],
) -> Vec<Value> {
    let (agents, _) = agents(trees);
    let open = |run: &str| -> Result<bool> {
        let out = process::run(
            Command::new(program)
                .args(["board", "list", "--json", "--run", run])
                .env_remove("CREDENTIALS_DIRECTORY"),
            Duration::from_secs(10),
            1024 * 1024,
        )?;
        let reply: Value = serde_json::from_slice(&out.stdout)?;
        let list = reply["result"]["questions"].as_array();
        Ok(list.ok_or("board")?.iter().any(|question| {
            question["state"] == "open" && question["actions"][0]["kind"] == "review"
        }))
    };
    agents
        .into_iter()
        .filter(|agent| native::reviewed(home, Path::new(text(&agent["worktreePath"]))))
        .map(|mut agent| agent["handle"].take())
        .filter(|agent| {
            let mut own = runs
                .iter()
                .filter(|run| run["coordinator_handle"] == *agent && handle(text(&run["id"])));
            own.any(|run| open(text(&run["id"])).unwrap_or_else(|_| before.contains(agent)))
        })
        .collect()
}

/// The steps of each spine session of the last week. `null` is a failed reading.
fn timing(program: &OsStr, at: i64) -> Value {
    let since = iso(at - 7 * 86400000).unwrap_or_default();
    let Ok(out) = process::run(
        Command::new(program)
            .args(["spine-timing", "--since", &since])
            .env_remove("CREDENTIALS_DIRECTORY"),
        Duration::from_secs(20),
        1024 * 1024,
    ) else {
        return Value::Null;
    };
    let rows = out
        .stdout
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(serde_json::from_slice)
        .collect::<serde_json::Result<Vec<Value>>>();
    match rows {
        Ok(rows) if out.code == 0 => Value::Array(rows),
        _ => Value::Null,
    }
}

impl Inventory {
    /// The timing reading takes seconds, so a continuous collector goes on without it.
    fn history(&mut self, at: i64, wait: bool) -> Option<Value> {
        let program = program()?;
        if self.timing.is_none() && at >= self.next {
            self.next = at + 60000;
            self.timing = Some(std::thread::spawn(move || timing(&program, at)));
        }
        if let Some(job) = self.timing.take_if(|job| wait || job.is_finished())
            && let Ok(rows @ Value::Array(_)) = job.join()
        {
            self.history = Some((at, rows))
        }
        Some(kept(&self.history, at, KEEP))
    }

    /// The board can stand on another computer, so a continuous collector goes on without it.
    fn asked(&mut self, home: &Path, inventory: &Value, at: i64, wait: bool) {
        let Some(program) = program() else { return };
        let (Some(trees), Some(runs)) = (
            inventory["worktrees"].as_array(),
            inventory["runs"].as_array(),
        ) else {
            return;
        };
        if self.asking.is_none() && at >= self.review {
            self.review = at + REVIEWS;
            let (home, trees, runs) = (home.to_owned(), trees.clone(), runs.clone());
            let before = self.reviews.clone();
            self.asking = Some(std::thread::spawn(move || {
                reviews(&program, &home, &trees, &runs, &before)
            }));
        }
        if let Some(job) = self.asking.take_if(|job| wait || job.is_finished())
            && let Ok(open) = job.join()
        {
            self.reviews = open
        }
    }

    pub(super) fn read(&mut self, home: &Path, wait: bool) -> Value {
        let mut inventory = self.read_with(wait, |args| orca(args, Duration::from_secs(10)).ok());
        self.asked(home, &inventory, now(), wait);
        inventory["reviews"] = self.reviews.clone().into();
        inventory
    }

    fn read_with(&mut self, wait: bool, ask: fn(&[&str]) -> Option<Value>) -> Value {
        let at = now();
        let mut inventory = json!({});
        // The first pass has no earlier answer to show.
        let patient = wait || !std::mem::replace(&mut self.started, true);
        let end = Instant::now() + PATIENCE;
        for (reading, (_, args)) in self.readings.iter_mut().zip(FIELDS) {
            reading
                .job
                .get_or_insert_with(|| std::thread::spawn(move || ask(args)));
        }
        for (reading, (field, _)) in self.readings.iter_mut().zip(FIELDS) {
            while !patient
                && Instant::now() < end
                && reading.job.as_ref().is_some_and(|job| !job.is_finished())
            {
                std::thread::sleep(Duration::from_millis(10))
            }
            if let Some(job) = reading.job.take_if(|job| patient || job.is_finished()) {
                match job.join().ok().flatten() {
                    Some(result) => reading.last = Some((at, result)),
                    // Only the agents and the bots stay after a failed reading.
                    None if field != "bots" && field != "worktrees" => reading.last = None,
                    None => (),
                }
            }
            let keep = if field == "worktrees" {
                KEEP_AGENTS
            } else {
                KEEP
            };
            let mut result = kept(&reading.last, at, keep);
            if result["truncated"] == true || !result["nextCursor"].is_null() {
                inventory["truncated"] = true.into();
                // Only a cut list of agents hides a session.
                if field == "worktrees" {
                    inventory["partial"] = true.into()
                }
            }
            inventory[field] = result[field].take();
        }
        if let Some(rows) = self.history(at, wait) {
            inventory["history"] = rows
        }
        inventory
    }
}

fn kept(last: &Option<(i64, Value)>, at: i64, keep: i64) -> Value {
    last.as_ref()
        .filter(|(read, _)| at - read < keep)
        .map(|(_, rows)| rows.clone())
        .unwrap_or_default()
}

/// Two records say how far a session is, the gates of its launcher state and the steps of its transcript.
/// The furthest one counts. The session number joins them, so a new session in the same folder never takes an old step.
pub(super) fn join(sessions: &mut [Value], rows: &[Value]) {
    for s in sessions {
        let row = rows
            .iter()
            .find(|r| s["nativeId"].is_string() && r["session"] == s["nativeId"]);
        if let Some(row) = row {
            s["startedAt"] = row["start"].clone()
        }
        // A freeform session has its checklist instead of the steps of the spine.
        if s["mode"] == "freeform" {
            s["stage"] = Value::Null;
            s["stepStartedAt"] = Value::Null;
        } else if let Some(entered) = row.map(|r| &r["entered"])
            && let Some(stage) = STAGES.split_whitespace().rfind(|k| entered[*k].is_u64())
            && rank(&stage.into()) > rank(&s["stage"])
        {
            s["stepStartedAt"] = entered[stage].clone();
            s["stage"] = stage.into()
        }
    }
}

/// The harvested tasks of the last day that have left the scene. `complete` says that no session can be missing in `sessions`.
pub(super) fn finished(input: &Value, sessions: &[Value], complete: bool) -> Value {
    if input.get("history").is_none() {
        return Value::Null;
    }
    let unavailable = json!({"status":"unavailable"});
    let Some(rows) = input["history"].as_array().filter(|_| complete) else {
        return unavailable;
    };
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
        // Fragments of one task share its tool and folder name. A withheld name cannot join them.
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
        let model = stages.values().filter_map(|spent| spent["model"].as_u64());
        task["seconds"] = model
            .fold(
                task["seconds"].as_u64().unwrap_or_default(),
                u64::saturating_add,
            )
            .into();
        *finalized |= row["entered"]["finalize"].is_u64();
        *active |= sessions
            .iter()
            .any(|s| s["nativeId"] == id || s["name"] == name && s["tool"] == agent);
    }
    let since = now() / 1000 - 26 * 3600;
    let mut tasks: Vec<_> = groups
        .into_values()
        .filter_map(|(task, done, active)| {
            (done && !active && task["end"].as_i64().is_some_and(|t| t >= since)).then_some(task)
        })
        .collect();
    // A task without a name is known to be gone only when every session has a number.
    if tasks.iter().any(|t| t["name"].is_null()) && sessions.iter().any(|s| s["nativeId"].is_null())
    {
        return unavailable;
    }
    tasks.sort_by_key(|t| t["end"].as_u64());
    json!({"status":"read","tasks":tasks})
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_slow_reading_does_not_hold_the_pass() {
        static SLOW: AtomicBool = AtomicBool::new(false);
        let ask = |args: &[&str]| {
            let slow = SLOW.load(Ordering::SeqCst);
            let field = FIELDS.iter().find(|(_, a)| *a == args)?.0;
            if slow && field == "bots" {
                std::thread::sleep(PATIENCE * 4)
            }
            Some(json!({field: [{"new": slow}]}))
        };
        let mut source = Inventory::default();
        assert_eq!(source.read_with(false, ask)["bots"][0]["new"], false);
        SLOW.store(true, Ordering::SeqCst);
        let start = Instant::now();
        let second = source.read_with(false, ask);
        assert!(start.elapsed() < PATIENCE * 3, "{:?}", start.elapsed());
        assert_eq!(second["worktrees"][0]["new"], true);
        assert_eq!(second["bots"][0]["new"], false, "the last answer stays");
    }

    #[test]
    fn a_failed_list_of_agents_keeps_the_last_one_for_90_seconds() {
        let good: fn(&[&str]) -> Option<Value> = |args| {
            let field = FIELDS.iter().find(|(_, a)| *a == args)?.0;
            Some(json!({field: [{"path": "/w"}]}))
        };
        let mut source = Inventory::default();
        source.read_with(true, good);
        source.readings[0].last.as_mut().unwrap().0 -= 80000;
        let failed = source.read_with(true, |_| None);
        assert_eq!(failed["worktrees"][0]["path"], "/w");
        assert_eq!(failed["runs"], Value::Null, "failed runs stay empty");
        // A host that is really gone leaves after that time.
        source.readings[0].last.as_mut().unwrap().0 -= 10000;
        assert_eq!(source.read_with(true, |_| None)["worktrees"], Value::Null);
        // A good answer brings it back.
        assert!(source.read_with(true, good)["worktrees"].is_array());
    }

    #[test]
    fn only_an_open_review_question_on_the_board_marks_its_agent() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        // The stand-in for the board answers with the file of the Run that it is asked for.
        let board = home.join("board");
        let script = r#"#!/bin/sh
[ "$1 $2 $3 $4" = "board list --json --run" ] && exec cat "${0%/*}/$5"
"#;
        slop_testkit::api::write_program(&board, script, 0o700);
        let answer = |run: &str, state: &str, kind: &str| {
            let question =
                json!({"number":7,"state":state,"title":"omit-me","actions":[{"kind":kind}]});
            let reply = json!({"v":1,"ok":true,"exit_code":0,"result":{"questions":[question]}});
            fs::write(home.join(run), reply.to_string()).unwrap()
        };
        let mut trees = Vec::new();
        let mut runs = Vec::new();
        for (name, gates) in [
            ("asked", "end_review end_review"),
            ("answered", "end_review end_review"),
            ("other", "plan_review plan_review"),
            ("first", "plan_review support_review end_review"),
            ("shipped", "end_review end_review deliver"),
            ("silent", "end_review deliver proof end_review"),
        ] {
            let workspace = home.join(name);
            let state = workspace.join(".slopmeister-config");
            fs::create_dir_all(&state).unwrap();
            let file = state.join("stages.json");
            let rows: Vec<_> = gates.split(' ').map(|name| json!({"name":name})).collect();
            fs::write(&file, json!(rows).to_string()).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
            trees.push(json!({"path":workspace,"agents":[{"address":name,"state":"done","hasLivePty":true}]}));
            runs.push(json!({"id":format!("run_{name}"),"coordinator_handle":name}));
            answer(&format!("run_{name}"), "open", "review");
        }
        answer("run_answered", "answered", "review");
        answer("run_other", "open", "merge");
        let read = |before: &[Value]| reviews(board.as_os_str(), &home, &trees, &runs, before);
        assert_eq!(read(&[]), ["asked", "silent"]);
        // Without an answer of the board the last one counts.
        fs::remove_file(home.join("run_silent")).unwrap();
        assert_eq!(read(&["silent".into()]), ["asked", "silent"]);
        assert_eq!(read(&["answered".into()]), ["asked"]);
        // A Run without a real number has no answer, so it cannot keep the last one either.
        runs.push(json!({"id":"--all","coordinator_handle":"answered"}));
        let last = ["answered".into()];
        let kept = reviews(board.as_os_str(), &home, &trees, &runs, &last);
        assert_eq!(kept, ["asked"]);
        // A folder outside the home folder counts neither when its Git file points into it.
        let inside = home.join("asked");
        fs::rename(
            inside.join(".slopmeister-config"),
            inside.join("slopmeister-config"),
        )
        .unwrap();
        fs::write(inside.join(".git"), format!("gitdir: {}", inside.display())).unwrap();
        fs::copy(inside.join(".git"), home.join("answered/.git")).unwrap();
        answer("run_answered", "open", "review");
        let read = |home: &Path| reviews(board.as_os_str(), home, &trees, &runs, &[]);
        assert_eq!(read(&home), ["asked", "answered"]);
        assert_eq!(read(&inside), ["asked"]);
    }
}
