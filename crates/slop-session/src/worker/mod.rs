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
    )?;
    if code != 0 || reply["ok"] != true || reply["result"]["truncated"] != false {
        return Err("incomplete worker inventory".into());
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
        "interrupted":a["interrupted"]!=false,"state":state,"stateMinutes":stamp(&a["updatedAt"],t).map(|s|(t-s)/MINUTE),"wait":wait,"waitAt":wait_at,
        "last":last,"responseAt":done,"response":(!last.is_empty()).then(||hex::sha256(last.as_bytes()))})
}

pub(crate) fn local(paths: &[&str]) -> Result<Value, String> {
    local_with(
        paths,
        &mut crate::meter::identity::load_agy,
        &mut crate::workspace::occupants_rows,
    )
}

fn local_with(
    paths: &[&str],
    load_agy: &mut impl FnMut(&Path) -> Result<Vec<slop_transcripts::reader::Binding>, &'static str>,
    load_occupants: &mut impl FnMut() -> Result<String, String>,
) -> Result<Value, String> {
    if paths.is_empty() || paths.len() > LIMIT || !paths.iter().all(|s| valid(s)) {
        return Err("invalid activity paths".into());
    }
    let mut out = json!({});
    let mut store = crate::meter::identity::AgyStore::default();
    let mut occupants = None;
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
        if let Ok(id) = crate::meter::identity::Identity::read(Path::new(ws)) {
            match measure_id(
                ws,
                &id,
                &mut store,
                &mut occupants,
                load_agy,
                load_occupants,
            ) {
                Ok((m, incomplete)) => {
                    if incomplete {
                        out[*ws]["incomplete"] = true.into();
                    }
                    let client = m["tool"].as_str().unwrap();
                    out[*ws]["meter"][client] = m["count"].clone();
                    if client == "agy" {
                        out[*ws]["agy"] = m
                    }
                }
                Err(_) => out[*ws]["incomplete"] = true.into(),
            }
        }
    }
    Ok(out)
}

fn observe(host: &str, selected: Option<&BTreeSet<&str>>) -> Result<(Vec<Value>, Value), String> {
    let inventory = inventory(host)?;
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
        .is_some_and(|v| v.iter().any(|id| id == host))
        || scope["omittedHostSelectors"].as_array().is_some_and(|v| {
            v.iter()
                .any(|r| r["selector"] == format!("--environment {host}"))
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
    } else if host == "local" {
        local(&paths)?
    } else {
        crate::remote::request(
            host,
            Operation::WorkerStatus,
            json!({"host":host,"paths":paths}),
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
            rows.push(r)
        }
    }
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
            for key in ["removed", "owner", "waiting", "ci"] {
                r[key] = data[key].clone()
            }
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
mod tests;

fn measure_id(
    path: &str,
    id: &crate::meter::identity::Identity,
    store: &mut crate::meter::identity::AgyStore,
    occupants: &mut Option<Result<String, String>>,
    load_agy: &mut impl FnMut(&Path) -> Result<Vec<slop_transcripts::reader::Binding>, &'static str>,
    load_occupants: &mut impl FnMut() -> Result<String, String>,
) -> Result<(Value, bool), String> {
    let ws = Path::new(path);
    let live = if id.tool == "agy" {
        let rows = occupants
            .get_or_insert_with(load_occupants)
            .as_deref()
            .map_err(String::clone)?;
        crate::workspace::occupants_in(ws, rows)?
            .iter()
            .filter(|p| p["command"] == "agy" && p["cwd"] == path)
            .count()
            == 1
    } else {
        false
    };
    let count = id.count_with(store, load_agy);
    let incomplete = id.tool == "agy" && count == Err("unavailable-meter");
    Ok((
        json!({"tool":id.tool,"session":id.session_id,"count":count.ok(),"live":live}),
        incomplete,
    ))
}

pub(crate) fn measure(host: &str, path: &str) -> Result<Value, String> {
    if !valid(path) {
        return Err("invalid measurement path".into());
    }
    if host != "local" {
        return crate::remote::request(
            host,
            Operation::WorkerStatus,
            json!({"host":host,"measure":path}),
            false,
        );
    }
    let id = crate::meter::identity::Identity::read(Path::new(path))?;
    measure_id(
        path,
        &id,
        &mut crate::meter::identity::AgyStore::default(),
        &mut None,
        &mut crate::meter::identity::load_agy,
        &mut crate::workspace::occupants_rows,
    )
    .map(|(v, _)| v)
}
