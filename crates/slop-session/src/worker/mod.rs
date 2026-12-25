use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["worker", "live-starts"],
        flags: &[("paid", 0)],
    },
    Command {
        path: &["worker", "status"],
        flags: &[("environment", 1), ("host", 1)],
    },
    Command {
        path: &["worker", "watch"],
        flags: &[("run", 1), ("member", 4)],
    },
    Command {
        path: &["worker", "activity"],
        flags: &[],
    },
    Command {
        path: &["worker", "watch-ensure"],
        flags: &[],
    },
    Command {
        path: &["worker", "timer"],
        flags: &[],
    },
];

pub(crate) mod activity;
mod ci;
mod command;
mod merged;
mod progress;
mod reminder;
mod watch;
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_core::api::{envelope::Operation, hex};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub(crate) use watch::ensure;

const ORPHAN: &str = "no-orca-agent";
const SIGNED_OUT: &str = "claude-login";
const LIMIT: usize = 100;
const MINUTE: u64 = 60000;

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn stamp(value: &Value, now: u64) -> Option<u64> {
    value.as_u64().filter(|n| *n > 0 && *n <= now)
}

fn text(v: &Value) -> String {
    v.as_str()
        .unwrap_or("")
        .chars()
        .take(300)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
fn valid(ws: &str) -> bool {
    let path = Path::new(ws);
    ws.len() <= 4096
        && path.is_absolute()
        && path.file_name().is_some()
        && !ws.chars().any(char::is_control)
        && ws.split('/').skip(1).all(|s| !matches!(s, "" | "." | ".."))
}

pub(crate) fn own_host() -> Option<String> {
    crate::workspace::home()
        .ok()
        .and_then(|home| slop_core::api::hosts::own(&home.config().join("host")).ok())
}
pub(crate) fn is_local_host(host: &str) -> bool {
    host == "local" || own_host().as_deref() == Some(host)
}

pub(crate) fn inventory(host: &str) -> Result<Value, String> {
    if host.len() > 64 || !crate::plots::name(host) {
        return Err("invalid host".into());
    }
    let (code, mut reply) = crate::mail::orca(
        &[
            "worktree",
            "ps",
            "--environment",
            host,
            "--limit",
            "10000",
            "--agent-wait",
            "--json",
        ],
        "",
        Duration::from_secs(15),
    )
    .map_err(|e| {
        format!(
            "orca worktree ps failed for environment {host}: {}. Retry and check that Orca is running.",
            e.trim_end_matches('.')
        )
    })?;
    if code != 0 || reply["ok"] != true {
        let msg = text(&reply["error"]["message"]);
        let unknown =
            reply["error"]["code"] == "invalid_argument" || msg.contains("Unknown Orca server");
        let detail = if msg.is_empty() {
            format!("exit {code}")
        } else {
            msg
        };
        let next = if unknown {
            "Use --environment local or a paired alias from hosts.json."
        } else {
            "Retry and check that Orca is running."
        };
        return Err(format!(
            "orca worktree ps failed for environment {host}: {}. {next}",
            detail.trim_end_matches('.')
        ));
    }
    if reply["result"]["truncated"] != false {
        return Err(format!(
            "orca worktree ps returned a truncated inventory for environment {host}. Retry and check that Orca is running."
        ));
    }
    let result = reply["result"].take();
    let trees = result["worktrees"]
        .as_array()
        .filter(|a| a.len() <= 10000)
        .ok_or("invalid worker inventory")?;
    for tree in trees {
        if !tree["agents"].as_array().is_some_and(|a| {
            a.iter().all(|v| {
                v.is_object() && (v["hasLivePty"].is_null() || v["hasLivePty"].is_boolean())
            })
        }) || !tree["path"].as_str().is_some_and(valid)
        {
            return Err("invalid agent group".into());
        }
    }
    Ok(result)
}

fn row(ws: &str, repo: &str, a: &Value, t: u64) -> Value {
    let state = match a["state"].as_str() {
        Some(s) if !s.is_empty() && s != ORPHAN => text(&a["state"]),
        _ => "unknown".into(),
    };
    let last = text(&a["lastAssistantMessage"]);
    let done = (state == "done" && !last.is_empty())
        .then(|| stamp(&a["stateStartedAt"], t))
        .flatten();
    let mut wait_at = None;
    let wait = match a.get("agentWait") {
        Some(Value::Null) => Value::Null,
        Some(v) if matches!(v["source"].as_str(), Some("title" | "hook" | "prompt-text")) => {
            wait_at = stamp(&v["since"], t);
            "interactive".into()
        }
        Some(v) if v["kind"].as_str().is_some_and(|s| !s.is_empty()) => {
            text(&v["kind"]).chars().take(40).collect::<String>().into()
        }
        _ => "unknown".into(),
    };
    let tool = if a["agentType"] == "antigravity" {
        "agy".into()
    } else {
        text(&a["agentType"])
    };
    json!({"workspace":ws,"repo":repo,"tool":tool,"orcaSessionId":text(&a["orcaSessionId"]),"live":a["hasLivePty"]==true,
        "interrupted":a["interrupted"]!=false,"state":state,"turnEnded":a["mainAgent"]["state"]=="done","stateMinutes":stamp(&a["updatedAt"],t).map(|s|(t-s)/MINUTE),"wait":wait,"waitAt":wait_at,
        "last":last,"responseAt":done,"response":(!last.is_empty()).then(||hex::sha256(last.as_bytes()))})
}

fn retry_agy(
    db: &Path,
    delay: Duration,
    load: &mut impl FnMut(&Path) -> Result<Vec<slop_transcripts::reader::Binding>, &'static str>,
) -> Result<Vec<slop_transcripts::reader::Binding>, &'static str> {
    let mut last = Err("unavailable-meter");
    for attempt in 0..3 {
        last = load(db);
        if last.is_ok() || attempt == 2 {
            break;
        }
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    last
}

fn load_agy_retry(db: &Path) -> Result<Vec<slop_transcripts::reader::Binding>, &'static str> {
    retry_agy(
        db,
        Duration::from_millis(25),
        &mut crate::meter::identity::load_agy,
    )
}

pub(crate) fn local(paths: &[&str]) -> Result<Value, String> {
    local_in(paths, &mut crate::workspace::occupants_rows)
}

fn local_in(
    paths: &[&str],
    load_occupants: &mut impl FnMut() -> Result<String, String>,
) -> Result<Value, String> {
    local_with(
        paths,
        &mut load_agy_retry,
        load_occupants,
        &mut command::load_table,
    )
}

fn local_with(
    paths: &[&str],
    load_agy: &mut impl FnMut(&Path) -> Result<Vec<slop_transcripts::reader::Binding>, &'static str>,
    load_occupants: &mut impl FnMut() -> Result<String, String>,
    load_procs: &mut impl FnMut() -> Result<BTreeMap<u32, command::Proc>, String>,
) -> Result<Value, String> {
    if paths.is_empty() || paths.len() > LIMIT || !paths.iter().all(|s| valid(s)) {
        return Err("invalid activity paths".into());
    }
    let mut out = json!({});
    let mut store = crate::meter::identity::AgyStore::default();
    let mut occupants = None;
    let mut signatures = crate::workspace::Signatures::default();
    let mut procs = None;
    for ws in paths {
        out[*ws] = match activity::read(Path::new(ws), now()) {
            Ok(data) => data,
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && crate::node::retired(Path::new(ws)) =>
            {
                json!({"retired":true})
            }
            Err(_) => Value::Null,
        };
        let mut tool = None;
        let mut stands = false;
        if let Ok(id) = crate::meter::identity::Identity::read(Path::new(ws)) {
            tool = Some(id.tool.clone());
            if out[*ws].is_object() && out[*ws]["retired"] != true {
                out[*ws]["tool"] = id.tool.clone().into();
                // A planned stop removes the launch record or leaves its own mark beside it.
                stands = !crate::account::stopped(&id);
            }
            match measure_id(
                ws,
                &id,
                &mut store,
                &mut occupants,
                &mut signatures,
                load_agy,
                load_occupants,
            ) {
                Ok((mut m, incomplete)) => {
                    if incomplete {
                        out[*ws]["incomplete"] = true.into();
                    }
                    out[*ws]["login"] = m["login"].take();
                    let client = m["tool"].as_str().unwrap();
                    out[*ws]["meter"][client] = m["count"].clone();
                    if client == "agy" {
                        out[*ws]["agy"] = m
                    }
                }
                Err(_) => out[*ws]["incomplete"] = true.into(),
            }
        }
        if out[*ws].is_object() && out[*ws]["retired"] != true {
            let found = occupants
                .get_or_insert_with(&mut *load_occupants)
                .as_deref()
                .ok()
                .and_then(|rows| {
                    crate::workspace::occupants_in(Path::new(ws), rows, &mut signatures).ok()
                });
            // An unread process list proves no end.
            let gone = |found: &Vec<Value>| {
                found
                    .iter()
                    .all(|p| p["command"].as_str() != tool.as_deref())
            };
            out[*ws]["ended"] = (stands && found.as_ref().is_some_and(gone)).into();
            let running = found.and_then(|found| {
                let table = procs.get_or_insert_with(&mut *load_procs).as_ref().ok()?;
                command::running_in(
                    Path::new(ws),
                    tool.as_deref(),
                    &found,
                    table,
                    std::process::id(),
                )
            });
            out[*ws]["runningCommand"] = running.unwrap_or_else(|| "unknown".into());
        }
    }
    Ok(out)
}

fn observe(host: &str, selected: Option<&BTreeSet<&str>>) -> Result<(Vec<Value>, Value), String> {
    observe_in(host, selected, &mut crate::workspace::occupants_rows)
}

fn observe_in(
    host: &str,
    selected: Option<&BTreeSet<&str>>,
    load_occupants: &mut impl FnMut() -> Result<String, String>,
) -> Result<(Vec<Value>, Value), String> {
    let target = if is_local_host(host) { "local" } else { host };
    let inventory = inventory(target)?;
    let t = now();
    let mut rows = vec![];
    let mut counts = BTreeMap::new();
    for tree in inventory["worktrees"].as_array().unwrap() {
        let path = tree["path"].as_str().unwrap();
        if selected.is_some_and(|set| !set.contains(path)) {
            continue;
        }
        for a in tree["agents"].as_array().unwrap() {
            rows.push(row(path, &text(&tree["repo"]), a, t));
            *counts.entry(path).or_insert(0) += 1
        }
    }
    let scope = &inventory["hostScope"];
    let omitted = scope["omittedHostIds"]
        .as_array()
        .is_some_and(|v| v.iter().any(|id| id == target))
        || scope["omittedHostSelectors"].as_array().is_some_and(|v| {
            v.iter()
                .any(|r| r["selector"] == format!("--environment {target}"))
        });
    let missing = selected
        .into_iter()
        .flatten()
        .copied()
        .filter(|p| !omitted && !counts.contains_key(p))
        .collect::<Vec<_>>();
    let paths = counts
        .iter()
        .filter_map(|(p, n)| (*n == 1).then_some(*p))
        .chain(missing.iter().copied())
        .take(LIMIT)
        .collect::<Vec<_>>();
    let proof = if paths.is_empty() {
        Value::Null
    } else if target == "local" {
        local_in(&paths, load_occupants)?
    } else {
        crate::remote::request(
            target,
            Operation::WorkerStatus,
            json!({"host":target,"paths":paths}),
            false,
        )
        .unwrap_or_default()
    };
    for p in missing {
        if proof[p] == json!({"retired":true}) {
            rows.push(json!({"workspace":p,"retired":true}));
        } else if complete(&proof[p]) {
            let mut r = row(p, "", &Value::Null, t);
            r["state"] = ORPHAN.into();
            r["ended"] = proof[p]["ended"].clone();
            if let Some(saved_tool) = proof[p]["tool"]
                .as_str()
                .filter(|s| matches!(*s, "claude" | "codex" | "agy" | "opencode"))
            {
                r["tool"] = saved_tool.into();
            }
            rows.push(r)
        }
    }
    // A worker can save a file while the read above runs.
    let t = now();
    let proofs = proof.as_object().into_iter().flatten();
    let answered = proofs.filter_map(|(_, v)| stamp(&v["login"]["answered"], t));
    let answered = answered.max();
    for r in &mut rows {
        if r["retired"] == true {
            continue;
        }
        let path = r["workspace"].as_str().unwrap();
        let data = &proof[path];
        let unique = counts.get(path).is_none_or(|c| *c == 1);
        let known = complete(data) && unique;
        let incomplete = unique && !complete(data);
        r["activityRead"] = known.into();
        r["release"] = data["release"]
            .as_str()
            .filter(|v| known && slop_core::api::hex::is_lower_hex(v, 64))
            .into();
        if known {
            for key in ["notesAt", "workAt"] {
                r[key] = stamp(&data[key], t).into()
            }
            for key in ["removed", "owner", "waiting", "waitingOn", "ci"] {
                r[key] = data[key].clone()
            }
            r["task"] = data["task"]
                .as_str()
                .filter(|s| crate::plots::name(s))
                .into();
            r["runningCommand"] = running_command(&data["runningCommand"]);
            // An older paired host sends no `login`. An answer of any worker shows a new sign-in.
            r["answered"] = answered.into();
            r["signedOut"] = stamp(&data["login"]["signedOut"], t)
                .filter(|at| Some(*at) > answered)
                .into();
            if r["live"] == true && !r["signedOut"].is_null() {
                r["wait"] = SIGNED_OUT.into()
            }
            if data["taken"].is_object() {
                r["taken"] = data["taken"].clone()
            }
        } else {
            r["runningCommand"] = Value::Null;
        }
        if r["tool"] == "agy" && data["agy"]["live"] == true {
            r["live"] = true.into()
        }
        let count = &data["meter"][r["tool"].as_str().unwrap()];
        r["compactions"] = if incomplete {
            "incomplete".into()
        } else if r["live"] == true && count.is_u64() {
            count.clone()
        } else {
            "unknown".into()
        };
        r["launchConfiguration"] = "unknown".into();
    }
    let mut summary = Value::Null;
    if scope.is_object() {
        for key in ["hostIds", "omittedHostIds"] {
            summary[key] = scope[key]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter(|v| v.is_string())
                        .map(text)
                        .collect::<Vec<_>>()
                })
                .into()
        }
        if let Some(items) = scope["omittedHostSelectors"].as_array() {
            summary["omittedHostSelectors"] = items
                .iter()
                .filter(|i| i.is_object())
                .map(|r| json!({"hostId":text(&r["hostId"]),"selector":text(&r["selector"])}))
                .collect();
        }
    }
    Ok((rows, summary))
}
fn complete(v: &Value) -> bool {
    v["incomplete"] != true
        && v["removed"]
            .as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        && ["notesAt", "workAt"]
            .iter()
            .all(|k| v.get(k).is_some_and(|v| v.is_null() || v.is_u64()))
}

fn running_command(v: &Value) -> Value {
    if v == "unknown" {
        return v.clone();
    }
    let Some(name) = v["name"].as_str() else {
        return Value::Null;
    };
    let Some(secs) = v["ageSeconds"].as_u64() else {
        return Value::Null;
    };
    let clean = command::sanitize_comm(name);
    if clean.is_empty() {
        return Value::Null;
    }
    let mut out = json!({"name":clean,"ageMinutes":secs/60,"ageSeconds":secs});
    if let Some(cpu_ms) = v["cpuMs"].as_u64() {
        out["cpuMs"] = cpu_ms.into();
    }
    if let Some(map) = v["cpuPids"].as_object() {
        let mut pids = serde_json::Map::new();
        for (k, val) in map.iter().take(64) {
            if let (Ok(pid), Some(ms)) = (k.parse::<u32>(), val.as_u64())
                && pid > 0
            {
                pids.insert(pid.to_string(), ms.into());
            }
        }
        if !pids.is_empty() {
            out["cpuPids"] = Value::Object(pids);
        }
    }
    out
}

pub(crate) mod status;
use status::status;
pub(crate) fn run(command: &str, args: &[&str], m: &ArgMatches) -> Result<Value, String> {
    match command {
        "activity" => local(args),
        "watch" if args.is_empty() => watch::arm(m),
        "watch-ensure" if args.is_empty() => ensure(),
        "timer" if args.is_empty() => watch::timer(),
        "status" if args.is_empty() => {
            let host = m.get_one::<String>("host");
            let env = m.get_one::<String>("environment");
            if host.is_some() && env.is_some() {
                return Err("choose one host".into());
            }
            status(host.or(env).map_or("local", String::as_str))
        }
        _ => Err("invalid worker command".into()),
    }
}
#[cfg(test)]
mod late_tests;
#[cfg(test)]
mod tests;

fn measure_id(
    path: &str,
    id: &crate::meter::identity::Identity,
    store: &mut crate::meter::identity::AgyStore,
    occupants: &mut Option<Result<String, String>>,
    signatures: &mut crate::workspace::Signatures,
    load_agy: &mut impl FnMut(&Path) -> Result<Vec<slop_transcripts::reader::Binding>, &'static str>,
    load_occupants: &mut impl FnMut() -> Result<String, String>,
) -> Result<(Value, bool), String> {
    let ws = Path::new(path);
    let live = if id.tool == "agy" {
        let rows = occupants
            .get_or_insert_with(load_occupants)
            .as_deref()
            .map_err(String::clone)?;
        crate::workspace::occupants_in(ws, rows, signatures)?
            .iter()
            .filter(|p| p["command"] == "agy" && p["cwd"] == path)
            .count()
            == 1
    } else {
        false
    };
    let mut login = crate::meter::identity::Login::default();
    let count = id.count_with(store, load_agy, &mut login);
    let at = |time: Option<String>| ci::parse_rfc3339_ms(&json!(time));
    let incomplete = id.tool == "agy" && count == Err("unavailable-meter");
    Ok((
        json!({"tool":id.tool,"session":id.session_id,"count":count.ok(),"live":live,
            "login":{"answered":at(login.0),"signedOut":at(login.1)}}),
        incomplete,
    ))
}

pub(crate) fn measure(host: &str, path: &str) -> Result<Value, String> {
    if !valid(path) {
        return Err("invalid measurement path".into());
    }
    let target = if is_local_host(host) { "local" } else { host };
    if target != "local" {
        return crate::remote::request(
            target,
            Operation::WorkerStatus,
            json!({"host":target,"measure":path}),
            false,
        );
    }
    let id = crate::meter::identity::Identity::read(Path::new(path))?;
    measure_id(
        path,
        &id,
        &mut crate::meter::identity::AgyStore::default(),
        &mut None,
        &mut crate::workspace::Signatures::default(),
        &mut crate::meter::identity::load_agy,
        &mut crate::workspace::occupants_rows,
    )
    .map(|(v, _)| v)
}
