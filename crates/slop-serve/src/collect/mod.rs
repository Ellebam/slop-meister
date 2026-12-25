mod github;
mod icons;
mod native;
mod platform;
mod send;
mod source;
pub(crate) mod timing;
use crate::{
    board::Result,
    receive::{
        self,
        platform::aged,
        snapshot::{iso, now, project, text},
    },
};
use serde_json::{Value, json};
use slop_core::{
    Command,
    api::{lock::Lock, state},
};
use std::{
    env, fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["spine-timing"],
        flags: &[("live", 0), ("since", 1)],
    },
    Command {
        path: &["collect"],
        flags: &[("continuous", 0), ("recording", 1)],
    },
];

fn context(sessions: &mut [Value], node: &str) -> Vec<Value> {
    let mut list = Vec::<Value>::new();
    for s in sessions {
        s["workspaceId"] = format!("{}:workspace", text(&s["id"])).into();
        if s["plot"].is_string() && s["plot"] != "unknown" {
            s["plotId"] = format!("{node}:plot:{}", text(&s["plot"])).into()
        }
        for (kind, key, label) in [
            ("project", "projectId", "project"),
            ("plot", "plotId", "plot"),
            ("workspace", "workspaceId", "name"),
        ] {
            if !s[key].is_string() {
                continue;
            }
            if let Some(item) = list.iter_mut().find(|r| r["id"] == s[key]) {
                if let Some(agents) = item["agents"].as_array_mut() {
                    agents.push(s["id"].clone())
                }
            } else if list.len() < 200 {
                let parent = if kind == "workspace" {
                    s["projectId"]
                        .as_str()
                        .or(s["plotId"].as_str())
                        .unwrap_or(node)
                } else {
                    node
                };
                list.push(json!({"id":s[key],"kind":kind,"name":s[label],"agents":[s["id"]],"parent":parent}))
            }
        }
    }
    if list.len() < 200 {
        list.push(json!({"id":format!("{node}:vault"),"kind":"vault","name":format!("{node} vault"),"parent":node,"availability":"unavailable","agents":[]}))
    }
    list
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn tool(agent: &str) -> &'static str {
    match agent {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "agy" | "antigravity" => "Antigravity",
        _ => "unknown",
    }
}

fn sample(
    home: &Path,
    node: &str,
    inventory: &Value,
    previous: &Value,
    batch: Option<&slop_transcripts::api::Batch>,
    platform: Option<&platform::Platform>,
) -> Result<(Value, Value)> {
    let mut pass = native::Pass::default();
    let mut sessions = Vec::new();
    let mut aliases = json!({});
    let mut sources = json!({});
    for (field, key) in [
        ("terminals", "worktrees"),
        ("runs", "runs"),
        ("inbox", "messages"),
    ] {
        sources[field] = inventory[key].is_array().into()
    }
    let mut truncated = inventory["truncated"] == true;
    let (agents, working) = source::agents(rows(&inventory["worktrees"]));
    truncated |= agents.len() > 200;
    for agent in agents.iter().take(200) {
        let handle = text(&agent["handle"]);
        let workspace = text(&agent["worktreePath"]);
        let name = Path::new(workspace)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unidentified terminal");
        let mut session = json!({"id":format!("{node}:{handle}"),"host":node,"tool":tool(text(&agent["agent"])),"status":"connected","state":agent["state"],"name":name,"role":"worker","mode":"unknown","plot":"unknown","branch":agent["branch"]});
        if pass
            .native(home, workspace, &mut session, &previous["sessions"])
            .is_err()
        {
            pass.unavailable += 1
        }
        // A done session has left the scene, unless it waits for an answer. Its next turn brings it back.
        // The question for one more review stands on the card of its session, so that one stays too.
        if session["state"] != "done"
            || matches!(text(&session["turn"]), "asks" | "approval")
            || rows(&inventory["reviews"]).contains(&agent["handle"])
        {
            sessions.push(session);
        }
    }
    source::join(&mut sessions, rows(&inventory["history"]));
    let complete =
        sources["terminals"] == true && inventory["partial"] != true && agents.len() <= 200;
    let finished = source::finished(inventory, &sessions, complete);
    let dispatcher = env::var("IKARUS_DISPATCHER").unwrap_or_default();
    let bots = rows(&inventory["bots"]);
    // Orca also lists the bots of a paired machine and names that machine. That machine shows them itself.
    let paired = |bot: &Value| !matches!(bot["server"], Value::Null | Value::Bool(false));
    let lead = bots
        .iter()
        .find(|b| !dispatcher.is_empty() && b["name"] == dispatcher.as_str())
        .map(|b| match text(&b["server"]["on"]) {
            _ if !paired(b) => node,
            "" => text(&b["server"]["name"]),
            on => on,
        })
        .filter(|host| !host.is_empty());
    for bot in bots.iter().filter(|b| !paired(b)).take(50) {
        let name = text(&bot["name"]);
        if !receive::handle(name) || name.len() > 64 {
            continue;
        }
        if sessions.len() == 200 {
            truncated = true;
            break;
        }
        let mut s = json!({"id":format!("{node}:bot:{name}"),"host":node,"name":name,"botId":bot["id"],"tool":tool(text(&bot["agent"])),
            "role":if dispatcher==name{"dispatcher"}else{"bot"},"plot":"bots","status":if bot["paused"]==true{"disconnected"}else{"connected"}});
        if inventory["worktrees"].is_array() {
            s["state"] = if working.contains(&name) {
                "working"
            } else {
                "done"
            }
            .into()
        }
        if let Some(host) = lead.filter(|_| name != dispatcher) {
            s["manager"] = dispatcher.clone().into();
            s["managerHost"] = host.into()
        }
        if let Some(icon) = icons::load(home, name, text(&bot["id"])) {
            s["icon"] = icon.into()
        }
        sessions.push(s)
    }
    for run in rows(&inventory["runs"]).iter().take(100) {
        let id = text(&run["id"]);
        let handle = text(&run["coordinator_handle"]);
        if receive::handle(id) && receive::handle(handle) {
            aliases[format!("{node}:run:{id}")] = format!("{node}:{handle}").into()
        }
    }
    let mut events = source::messages(node, rows(&inventory["messages"]));
    if let Some(batch) = batch {
        truncated |= batch.truncated;
        let tokens = native::total(&batch.usage);
        if tokens > 0 {
            events.push(json!({"id":format!("{node}:batch:{}",previous["sequence"]),"kind":"model call","sender":format!("{node}:collector"),"receiver":format!("{node}:model"),"tokens":tokens,"time":iso(now()),"rawType":"usage"}));
        }
    }
    events.extend(pass.events);
    truncated |= events.len() > 1000;
    events.truncate(1000);
    let at = now();
    let sequence = previous["sequence"]
        .as_u64()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or("sequence")?;
    let epoch = previous["epoch"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| at.to_string());
    let contexts = context(&mut sessions, node);
    let mut snapshot = project(
        &json!({"version":2,"epoch":epoch,"sequence":sequence,"sessions":sessions,"events":events,"contexts":contexts,"aliases":aliases,"platform":platform.map(platform::Platform::block),
        "host":{"id":node,"sampledAt":iso(at),"inventoryAt":iso(at),"sources":sources,"truncated":truncated,
        "status":if pass.unavailable==0{"live"}else{"partial"},"progress":{"status":match inventory.get("history"){Some(Value::Array(_))=>"read",Some(_)=>"unavailable",None=>"off"},"sessions":rows(&inventory["history"]).len().min(200)},
        "finished":finished,"activity":{"gaps":pass.gaps,"unavailable":pass.unavailable,"bytesRead":pass.bytes,"dropped":0}}}),
        node,
        &Value::Null,
    )?;
    if let Some(block) = snapshot.get_mut("platform") {
        aged(block, now())
    }
    while serde_json::to_vec(&snapshot)?.len() > receive::LIMIT - 32 {
        snapshot["host"]["truncated"] = true.into();
        let events = snapshot["events"].as_array_mut().ok_or("events")?;
        if !events.is_empty() {
            events.truncate(events.len() / 2);
            continue;
        }
        let Some(bot) = snapshot["sessions"]
            .as_array_mut()
            .and_then(|s| s.iter_mut().rev().find(|b| b["icon"].is_string()))
        else {
            return Err("size".into());
        };
        if let Some(row) = bot.as_object_mut() {
            row.remove("icon");
            row.remove("iconRevision");
        }
    }
    if !inventory["worktrees"].is_array() {
        pass.cursors = previous["sessions"].clone();
    }
    Ok((
        snapshot,
        json!({"epoch":epoch,"sequence":sequence,"sessions":pass.cursors}),
    ))
}

pub(crate) fn start(args: &clap::ArgMatches) -> Result<()> {
    let node = env::var("IKARUS_HOST")?;
    let continuous = args.get_flag("continuous");
    let recording = args.get_one::<String>("recording");
    if recording.is_some() && (continuous || env::var_os("IKARUS_SEND_TARGET").is_some()) {
        return Err("offline replay only".into());
    }
    let input = recording
        .map(|file| -> Result<Value> {
            Ok(serde_json::from_slice(&native::small(
                Path::new(file),
                receive::LIMIT,
                false,
            )?)?)
        })
        .transpose()?;
    run(&node, continuous, input, None)
}

pub(crate) fn run(
    node: &str,
    continuous: bool,
    input: Option<Value>,
    batch: Option<&slop_transcripts::api::Batch>,
) -> Result<()> {
    if !receive::host(node) {
        return Err("node".into());
    }
    let home = PathBuf::from(env::var_os("HOME").ok_or("home")?);
    let dir = env::var_os("IKARUS_PUBLISH_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/state/ikarus"));
    if !dir.is_absolute() {
        return Err("directory".into());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o750)
        .create(&dir)?;
    if !dir.symlink_metadata()?.is_dir() {
        return Err("directory".into());
    }
    let _guard = Lock::acquire(&dir.join(".collect.lock"))?;
    let cursor_path = dir.join(".slop-cursor.json");
    let mut previous: Value = state::load(&cursor_path).unwrap_or_default();
    let mut sender = send::Sender::new(&home)?;
    let mut source = source::Inventory::default();
    let platform = if continuous {
        platform::Platform::start()?
    } else {
        None
    };
    let signals = home.join(native::SIGNALS);
    // A receiver gets no two snapshots within this time.
    let gap = Duration::from_millis(if sender.is_some() { 1250 } else { 400 });
    loop {
        let inventory = input
            .clone()
            .unwrap_or_else(|| source.read(&home, !continuous));
        // A signal that comes during the pass counts for the next one.
        let seen = changed(&signals);
        let (value, cursor) = sample(&home, node, &inventory, &previous, batch, platform.as_ref())?;
        if continuous
            && let Some(s) = &mut sender
            && s.send(&value).is_err()
        {
            sleep(PASS);
            continue;
        }
        receive::publish(&dir, node, &value)?;
        state::save(&cursor_path, &cursor)?;
        previous = cursor;
        if !continuous {
            if sender.is_some() {
                println!("{value}")
            }
            return Ok(());
        }
        pause(&signals, seen, gap)
    }
}

/// The time between two passes, also after a failed send.
const PASS: Duration = Duration::from_secs(2);

/// When a permission signal last appeared, changed or left.
fn changed(signals: &Path) -> Option<SystemTime> {
    signals.metadata().and_then(|m| m.modified()).ok()
}

/// Waits for the next pass. A permission signal newer than `seen` ends the wait, but never before `gap`.
fn pause(signals: &Path, seen: Option<SystemTime>, gap: Duration) {
    let start = Instant::now();
    while start.elapsed() < PASS && (start.elapsed() < gap || changed(signals) == seen) {
        sleep(Duration::from_millis(100))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_signal_ends_the_pause() {
        let wait = |gap, touch: bool| {
            let dir = tempfile::tempdir().unwrap();
            let seen = changed(dir.path());
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    sleep(Duration::from_millis(300));
                    if touch {
                        fs::write(dir.path().join("signal"), "").unwrap()
                    }
                });
                let start = Instant::now();
                pause(dir.path(), seen, gap);
                start.elapsed()
            })
        };
        let sending = Duration::from_millis(1250);
        std::thread::scope(|scope| {
            let quick = scope.spawn(|| wait(Duration::ZERO, true));
            let spaced = scope.spawn(|| wait(sending, true));
            let quiet = scope.spawn(|| wait(Duration::ZERO, false));
            assert!(quick.join().unwrap() < Duration::from_secs(1));
            assert!((sending..PASS).contains(&spaced.join().unwrap()));
            assert!(quiet.join().unwrap() >= PASS);
        });
    }
}
