use super::{
    LIMIT, ORPHAN, ci, now, observe,
    progress::{Member, Progress},
    reminder, valid,
};
use crate::{
    launch::{
        pin::Pin,
        watch::{owner, rebind},
    },
    workspace::{hash, private},
};
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state, validate};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) fn load(path: &Path) -> Result<Option<Value>, String> {
    match state::load(path) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => Ok(None),
        _ => Err("invalid watch state".into()),
    }
}
pub(super) fn save(path: &Path, data: &Value) -> Result<(), String> {
    state::save(path, data).map_err(|_| "cannot save worker watch".into())
}
fn dir() -> Result<PathBuf, String> {
    let cwd = env::current_dir().map_err(|_| "missing bot directory")?;
    let bots = PathBuf::from(env::var_os("HOME").ok_or("missing home")?).join(".orca/bots");
    if cwd.parent() != Some(&bots) || cwd.join(".slopmeister-tmp").is_symlink() {
        return Err("invalid bot workspace".into());
    }
    Ok(cwd.join(".slopmeister-tmp/worker-watch"))
}
fn workers(roster: &Value) -> Result<Vec<Member>, String> {
    let items: Vec<Member> =
        serde_json::from_value(roster["workers"].clone()).map_err(|_| "invalid watch roster")?;
    let mut keys = BTreeSet::new();
    let t = now();
    if items.len() > LIMIT {
        return Err(format!("watch supports at most {LIMIT} workers"));
    }
    for (index, w) in items.iter().enumerate() {
        let reason = if !valid(&w.workspace) {
            "use an absolute workspace path without . or .."
        } else if !crate::plots::name(&w.host) || w.host.len() > 64 {
            "use a valid host alias"
        } else if !keys.insert((&w.host, &w.workspace)) {
            "remove the duplicate host and workspace"
        } else if w.nudged > t || w.since > t {
            "use a past Unix timestamp in milliseconds or 0"
        } else if !w.session.is_empty() && !validate::is_uuid_lower(&w.session) {
            "use the lowercase session UUID or none"
        } else {
            continue;
        };
        return Err(format!("--member {}: {reason}", index + 1));
    }
    Ok(items)
}
pub(super) fn arm(m: &ArgMatches) -> Result<Value, String> {
    let run = m.get_one::<String>("run").ok_or(
        "Use --run bot:<name> and repeat --member <host> <absolute-path> <session-id|none> <nudge-ms|0> for each worker. Omit --member to stop the watch.",
    )?;
    let bot = owner(run).map_err(|e| format!("{e}. Use --run bot:<name> in that bot's chat."))?;
    let directory = dir()?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&directory)
        .map_err(|_| "watch directory unavailable")?;
    private(&directory)?;
    // The timer can publish a reminder or roster just before releasing control.
    let control = directory.join("control");
    let deadline = Instant::now() + Duration::from_secs(1);
    let lock = loop {
        match Lock::acquire(&control) {
            Ok(lock) => break lock,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return Err("watch busy".into()),
        }
    };
    let config = directory.join("roster.json");
    let old = load(&config)?.unwrap_or_default();
    let same = old["owner"] == bot;
    if !same && !old.is_null() {
        rebind(&old["owner"], &bot)?;
    }
    let rows = old["workers"].as_array();
    let mut items = vec![];
    for group in m.get_occurrences::<String>("member").into_iter().flatten() {
        let [host, path, id, n] = group
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| "invalid --member")?;
        if id.is_empty() {
            return Err("--member needs a session UUID or none".into());
        }
        let stamp = n
            .parse::<u64>()
            .map_err(|_| "--member needs the last nudge time in Unix milliseconds or 0")?;
        let mut item = Member {
            host: host.to_string(),
            workspace: path.to_string(),
            session: if id == "none" {
                String::new()
            } else {
                id.clone()
            },
            nudged: stamp,
            since: now(),
        };
        if let Some(s) = rows
            .and_then(|a| a.iter().find(|r| item.matches(r)))
            .and_then(|r| r["since"].as_u64())
        {
            item.since = s
        }
        items.push(item)
    }
    let roster = json!({"owner":bot,"workers":items});
    workers(&roster)?;
    if !same || items.is_empty() {
        reminder::cancel(&directory)?
    } else {
        if old != roster {
            reminder::retain(&directory, &items)?
        }
        clear_checked_stalls(&directory, &items)?;
    }
    save(&config, &roster)?;
    drop(lock);
    if items.is_empty() {
        return Ok(json!({"watch":"stopped","active":0}));
    }
    let mut status = ensure()?;
    if matches!(status["watch"].as_str(), Some("alive" | "restarted")) {
        status["watch"] = "armed".into();
    }
    Ok(status)
}

fn lease(directory: &Path, bot: &Value) -> Result<PathBuf, String> {
    let id = bot["handle"]
        .as_str()
        .filter(|s| validate::is_word(s, 128))
        .ok_or("invalid bot chat")?;
    Ok(directory.join(format!("timer-{id}")))
}

fn current_roster(directory: &Path) -> Result<Option<Value>, String> {
    let path = directory.join("roster.json");
    let Some(mut roster) = load(&path)? else {
        return Ok(None);
    };
    if let Ok(chat) = env::var("ORCA_AGENT_SESSION_ID")
        && roster["owner"]["handle"] != chat
    {
        let _guard = Lock::acquire(&directory.join("control")).map_err(|_| "watch busy")?;
        if load(&path)?.as_ref() != Some(&roster) {
            return Err("watch roster changed".into());
        }
        workers(&roster)?;
        let mut next = roster["owner"].clone();
        if !next.is_object() {
            return Err("invalid watch owner".into());
        }
        next["handle"] = chat.into();
        rebind(&roster["owner"], &next)?;
        // Outstanding reminders target the bot and survive a chat reset.
        roster["owner"] = next;
        save(&path, &roster)?;
    }
    Ok(Some(roster))
}

pub(crate) fn ensure() -> Result<Value, String> {
    let directory = dir()?;
    if directory
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        return Ok(json!({"watch":"idle","active":0}));
    }
    private(&directory)?;
    let Some(config) = current_roster(&directory)? else {
        return Ok(json!({"watch":"idle","active":0}));
    };
    let items = workers(&config)?;
    if items.is_empty() {
        return Ok(json!({"watch":"idle","active":0}));
    }
    let bot = &config["owner"];
    let chat = env::var("ORCA_AGENT_SESSION_ID");
    let path = lease(&directory, bot)?;
    if bot["workspace"] != json!(directory.parent().unwrap().parent().unwrap())
        || chat.as_ref().is_ok_and(|v| bot["handle"] != *v)
    {
        return Ok(json!({"watch":"skipped","active":0}));
    }
    let status = |state: &str| {
        let mut result = json!({"watch":state,"active":items.len()});
        if chat.is_ok() {
            let due = load(&directory.join("due.json"))?.unwrap_or_default();
            let mut board = 0;
            let mut ci = 0;
            for row in due["workers"].as_array().into_iter().flatten() {
                if items.iter().any(|w| {
                    row["host"] == w.host
                        && row["workspace"] == w.workspace
                        && row["orcaSessionId"] == w.session
                }) {
                    board += usize::from(row["board"]["error"].is_string());
                    ci += usize::from(row["review"] == "ci-stalled");
                }
            }
            if board + ci > 0 {
                result["board_errors"] = board.into();
                result["ci_alerts"] = ci.into();
                result["next"] = "Check references and run reasons in .slopmeister-tmp/worker-watch/due.json before acting.".into();
            }
        }
        Ok::<_, String>(result)
    };
    match Lock::acquire(&path) {
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
            return status("alive");
        }
        Err(_) => return Err("unsafe watch lease".into()),
        Ok(guard) => drop(guard),
    }
    let pin = Pin::select(None)?;
    // Resolve the installed binary before detaching. A worker checkout may be harvested.
    let mut child = Command::new(&pin.binary)
        .args(["worker", "timer"])
        .env("ORCA_AGENT_SESSION_ID", bot["handle"].as_str().unwrap())
        .env_remove("ORCA_TERMINAL_HANDLE")
        .env_remove("ORCA_BOT_TOOLS_TOKEN")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start installed watch timer")?;
    for _ in 0..100 {
        if Lock::acquire(&path).is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock) {
            return status("restarted");
        }
        if child.try_wait().map_err(|_| "timer unavailable")?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err("timer did not acquire its lease".into())
}
fn member_row<'a>(w: &Member, rows: &'a [Value]) -> Option<&'a Value> {
    let mut candidates = rows
        .iter()
        .filter(|r| r["workspace"] == w.workspace && (r["live"] == true || r["state"] == ORPHAN));
    candidates.next().filter(|r| {
        candidates.next().is_none()
            && r["orcaSessionId"] == w.session
            && (r["state"] == ORPHAN) == w.session.is_empty()
    })
}

fn utc_minute(ms: u64) -> Option<String> {
    if ms == 0 {
        return None;
    }
    let secs = i64::try_from(ms / 1000).ok()?;
    let dt = time::OffsetDateTime::from_unix_timestamp(secs).ok()?;
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02} UTC",
        dt.year(),
        dt.month() as u8,
        dt.day(),
        dt.hour(),
        dt.minute()
    ))
}

pub(super) fn escalation_question(
    run: &str,
    member: &Member,
    row: &Value,
    progress: &Progress,
    reference: &str,
) -> Value {
    let host = super::display_host(&member.host);
    let raw_worker = Path::new(&member.workspace)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&member.workspace);
    let worker: String = raw_worker
        .chars()
        .take(80)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let tool = row["tool"].as_str().unwrap_or("");
    let worker_label = if tool.is_empty() {
        worker.clone()
    } else {
        format!("{worker} ({tool})")
    };
    let task = row["task"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(&worker);
    let repo = row["repo"].as_str().unwrap_or("");
    let task_label = if repo.is_empty() {
        task.to_owned()
    } else {
        format!("{task} in {repo}")
    };
    let state = row["state"].as_str().unwrap_or("unknown");
    let wait_obs = if row["wait"].is_null() {
        "none"
    } else {
        row["wait"].as_str().unwrap_or("unknown")
    };
    let cmd_obs = match (
        row["runningCommand"]["name"].as_str(),
        row["runningCommand"]["ageMinutes"].as_u64(),
    ) {
        (Some(name), Some(mins)) => {
            format!("running local command {name} for {mins}m (no CPU progress for 20m)")
        }
        _ => "no running local command".into(),
    };
    let last_progress =
        utc_minute(progress.latest_progress()).unwrap_or_else(|| "none recorded".into());
    let work_note = match utc_minute(progress.last_work()) {
        Some(work) if work != last_progress => format!(" (worktree {work})"),
        _ => String::new(),
    };
    let first_wake = utc_minute(progress.last_wake().max(member.nudged))
        .unwrap_or_else(|| "none recorded".into());
    json!({
        "title": format!("Stalled worker {worker} on {host}"),
        "context": format!(
            "Worker: {worker_label} on {host}. Task: {task_label}. Observed: state {state}, wait {wait_obs}, {cmd_obs}. Last progress: {last_progress}{work_note}. First wake: {first_wake}; no new worktree progress since. Watch ref: {reference}."
        ),
        "recommendation": format!(
            "Have {run} inspect {worker} notes and terminal before restarting or leaving it running."
        ),
        "options": [
            format!("{run} inspects {worker} notes and terminal, then reports what blocks it"),
            format!("{run} redispatches {worker} in place from its saved notes"),
            format!("{run} keeps watching {worker} without interrupting it"),
            format!("Operator checks {worker} directly; {run} stops watching it")
        ]
    })
}

pub(super) fn sample(dir: &Path, config: &Value, items: &[Member]) -> Result<bool, String> {
    let file = dir.join("stalls.json");
    let mut groups = BTreeMap::<_, BTreeSet<_>>::new();
    for w in items {
        groups
            .entry(&w.host)
            .or_default()
            .insert(w.workspace.as_str());
    }
    let mut rows = BTreeMap::new();
    for (host, paths) in groups {
        if let Ok((r, _)) = observe(host, Some(&paths)) {
            rows.insert(host, r);
        }
    }
    let run = config["owner"]["run"].as_str().ok_or("missing manager")?;
    let mut remaining = Vec::new();
    for w in items {
        let mut matches = rows
            .get(&w.host)
            .into_iter()
            .flatten()
            .filter(|r| r["workspace"] == w.workspace);
        let mut member = w.clone();
        if let Some(r) = matches.next().filter(|_| matches.next().is_none()) {
            if r["retired"] == true {
                continue;
            }
            if r["live"] == true
                && r["activityRead"] == true
                && let Some(id) = r["orcaSessionId"]
                    .as_str()
                    .filter(|s| !s.is_empty() && *s != w.session)
                && super::status::replacement(&w.host, &w.workspace, id, run) == Ok(true)
            {
                member.session = id.into();
                member.since = now();
                member.nudged = 0;
            }
        }
        remaining.push(member);
    }
    // Read CI state outside the control lock with a bounded total deadline.
    let probe_deadline = Instant::now() + Duration::from_secs(15);
    let unknown = json!({"state":"unknown"});
    let mut samples = Vec::with_capacity(items.len());
    for w in items {
        let row = rows
            .get(&w.host)
            .and_then(|rows| member_row(w, rows))
            .unwrap_or(&unknown);
        let ci = ci::Target::from_value(&row["ci"])
            .filter(|_| row["activityRead"] == true)
            .and_then(|target| Some((ci::observe(&target, probe_deadline).ok()?, target)));
        samples.push((row, ci));
    }
    let guard = Lock::acquire(&dir.join("control")).map_err(|_| "watch busy")?;
    if load(&dir.join("roster.json"))?.as_ref() != Some(config) {
        return Ok(false);
    }
    if remaining != items && owner(run)? == config["owner"] {
        let roster = json!({"owner":config["owner"],"workers":remaining});
        workers(&roster)?;
        reminder::retain(dir, &remaining)?;
        save(&dir.join("roster.json"), &roster)?;
        return Ok(false);
    }
    let mut previous = load(&file)?.unwrap_or_else(|| json!({"workers":[]}));
    let saved = previous["workers"]
        .as_array()
        .ok_or("invalid saved stalls")?
        .clone();
    let mut progress = Vec::new();
    let mut due = vec![];
    let mut ci_actions = Vec::new();
    let mut ci_alert_runs: Vec<(usize, Vec<u64>)> = Vec::new();
    let mut ci_clear: Vec<Member> = Vec::new();
    let mut fast_tick = false;
    let t = now();
    for (slot, (w, (row, ci))) in items.iter().zip(&samples).enumerate() {
        let mut p: Progress = match saved.iter().find(|r| w.matches(r)) {
            Some(r) => {
                serde_json::from_value(r["stall"].clone()).map_err(|_| "invalid saved stall")?
            }
            None => Progress::default(),
        };
        if p.since != w.since {
            p = Progress::default();
            p.since = w.since
        }
        if let Some(item) = p.review(w, row, t) {
            due.push((slot, item))
        }
        if let Some(action) = p.stall(w, row, t) {
            let mut item = w.item(action);
            if row["runningCommand"].is_object() {
                item["runningCommand"] = row["runningCommand"].clone();
            }
            due.push((slot, item))
        }
        if let Some((runs, target)) = ci {
            let decision = p.ci(w, target, runs, t);
            ci_actions.extend(decision.actions.into_iter().map(|a| (slot, target, a)));
            fast_tick |= decision.fast_tick;
            if decision.clear_due {
                ci_clear.push(w.clone());
            }
            if let Some(alert) = decision.alert {
                ci_alert_runs.push((slot, decision.alert_runs));
                due.push((slot, alert));
            }
        }
        progress.push(p)
    }
    let mut persist = |entries: &[Progress]| {
        let current = json!({"workers":items.iter().zip(entries).map(|(w,p)|p.record(w)).collect::<Vec<_>>()});
        if current != previous {
            save(&file, &current)?;
            previous = current;
        }
        Ok::<(), String>(())
    };
    if !(ci_actions.is_empty() && ci_clear.is_empty() && due.is_empty())
        && owner(run)? != config["owner"]
    {
        return Ok(false);
    }
    reminder::clear_ci(dir, &ci_clear)?;
    if !due.is_empty() {
        let mut board_failed = false;
        for (index, item) in &mut due {
            if item["review"] != "escalate" {
                continue;
            }
            let i = *index;
            let key = json!([items[i], progress[i].last_wake()]).to_string();
            let reference = &hash(key.as_bytes())[..16];
            item["reference"] = reference.into();
            if let Some(receipt) = &progress[i].board
                && receipt["pending"] != true
            {
                item["board"] = receipt.clone();
                continue;
            }
            let recover = progress[i].board.is_some();
            let question = if recover {
                progress[i]
                    .board
                    .as_ref()
                    .and_then(|b| b.get("question"))
                    .cloned()
                    .unwrap_or_else(|| crate::board::legacy_escalate_question(reference))
            } else {
                escalation_question(run, &items[i], samples[i].0, &progress[i], reference)
            };
            if !board_failed {
                if !recover {
                    progress[i].board = Some(json!({"pending":true,"question":question}));
                    persist(&progress)?;
                }
                match crate::board::escalate(run, question, recover) {
                    Ok(receipt) => progress[i].board = Some(receipt),
                    Err(error) => {
                        // Never turn a failed reconciliation into permission to post again.
                        board_failed = true;
                        if !recover && error != "uncertain_mutation" {
                            progress[i].board = None;
                        }
                    }
                }
                persist(&progress)?;
            }
            item["board"] = if !board_failed {
                progress[i].board.clone().unwrap()
            } else if progress[i].board.is_some() {
                json!({"error":"unconfirmed","next":"Check the original board for this reference. Do not repost."})
            } else {
                json!({"error":"unavailable","next":"Check the worker and board availability. Do not nudge again."})
            };
        }
        let notice: Vec<_> = due.iter().map(|(_, v)| v.clone()).collect();
        reminder::deliver(dir, run, &notice)?;
        for (i, item) in due {
            progress[i].sent(item["review"].as_str().unwrap(), now())
        }
        for (i, ids) in ci_alert_runs {
            progress[i].sent_ci(&ids);
        }
    }
    persist(&progress)?;
    drop(guard);

    let deadline = Instant::now() + Duration::from_secs(30);
    for (slot, target, action) in ci_actions {
        let Some(path) = action.preflight(target, deadline) else {
            continue;
        };
        // A board wait or forge read can outlive the worker's shipping grant.
        let w = &items[slot];
        let selected = BTreeSet::from([w.workspace.as_str()]);
        let Ok((fresh, _)) = observe(&w.host, Some(&selected)) else {
            continue;
        };
        let current = member_row(w, &fresh).and_then(|r| ci::Target::from_value(&r["ci"]));
        if current.as_ref() != Some(target) || Instant::now() >= deadline {
            continue;
        }
        let guard = Lock::acquire(&dir.join("control")).map_err(|_| "watch busy")?;
        if load(&dir.join("roster.json"))?.as_ref() != Some(config) {
            return Ok(false);
        }
        let stamp = now();
        if !progress[slot].reserve(&target.head, action, stamp) {
            continue;
        }
        // Save just this write before releasing the lock. A lost POST reply consumes it.
        persist(&progress)?;
        drop(guard);
        match ci::post(target, &path, deadline) {
            ci::Outcome::SentOrUncertain => fast_tick |= matches!(action, ci::Action::Cancel(_)),
            ci::Outcome::NotSent => {
                let _guard = Lock::acquire(&dir.join("control")).map_err(|_| "watch busy")?;
                if load(&dir.join("roster.json"))?.as_ref() == Some(config) {
                    progress[slot].clear_unsent(&target.head, action, stamp);
                    persist(&progress)?;
                }
                break;
            }
        }
    }
    Ok(fast_tick)
}

fn clear_checked_stalls(directory: &Path, items: &[Member]) -> Result<(), String> {
    let stalls_path = directory.join("stalls.json");
    // Re-arming must never fail on an unreadable, corrupt, or newer-format stalls.json.
    let mut saved = load(&stalls_path).ok().flatten();
    let mut cleared = Vec::new();
    let mut changed = false;
    let t = now();
    if let Some(rows) = saved.as_mut().and_then(|v| v["workers"].as_array_mut()) {
        for item in items.iter().filter(|w| w.nudged == 0) {
            let has_due = reminder::has_stall(directory, item).unwrap_or(false);
            if let Some(row) = rows.iter_mut().find(|r| item.matches(r)) {
                if let Ok(mut p) = serde_json::from_value::<Progress>(row["stall"].clone()) {
                    if p.has_pending_board() {
                        continue;
                    }
                    if p.has_stall_notice() || has_due {
                        p.clear_stall(t);
                        *row = p.record(item);
                        cleared.push(item.clone());
                        changed = true;
                    }
                } else if has_due {
                    cleared.push(item.clone());
                }
            } else if has_due {
                cleared.push(item.clone());
            }
        }
    } else {
        for item in items.iter().filter(|w| w.nudged == 0) {
            if reminder::has_stall(directory, item).unwrap_or(false) {
                cleared.push(item.clone());
            }
        }
    }
    if changed && let Some(ref data) = saved {
        let _ = save(&stalls_path, data);
    }
    // Reminder cleanup is best-effort so transient Orca failures never refuse a re-arm.
    let _ = reminder::clear_stall(directory, &cleared);
    Ok(())
}

fn own_release() -> Option<String> {
    let exe = env::current_exe().ok()?.canonicalize().ok()?;
    let releases = crate::workspace::home()
        .ok()?
        .data()
        .join("releases")
        .canonicalize()
        .ok()?;
    let rel = exe.strip_prefix(releases).ok()?;
    let mut parts = rel.components();
    let id = parts.next()?.as_os_str().to_str()?;
    let bin = parts.next()?.as_os_str().to_str()?;
    if parts.next().is_none() && bin == "slop" && slop_core::api::hex::is_lower_hex(id, 64) {
        Some(id.to_owned())
    } else {
        None
    }
}

fn upgraded_binary(own: &str) -> Option<PathBuf> {
    let target = fs::read_link(crate::workspace::home().ok()?.data().join("current")).ok()?;
    let id = target.file_name().and_then(|v| v.to_str())?;
    if target != Path::new("releases").join(id) || id == own {
        return None;
    }
    let pin = Pin::select(None).ok()?;
    if pin.release.as_str() == own {
        return None;
    }
    Some(pin.binary)
}

pub(super) fn timer() -> Result<Value, String> {
    let directory = dir()?;
    private(&directory)?;
    let path = directory.join("roster.json");
    let initial = current_roster(&directory)?.ok_or("no watch roster")?;
    let bot = &initial["owner"];
    let file = lease(&directory, bot)?;
    if bot["workspace"] != json!(directory.parent().unwrap().parent().unwrap())
        || bot["handle"] != env::var("ORCA_AGENT_SESSION_ID").map_err(|_| "missing bot chat")?
    {
        return Err("different watch owner".into());
    }
    let _lease = Lock::acquire(&file).map_err(|_| "timer already running")?;
    let own = own_release();
    let maybe_upgrade = || {
        if let Some(id) = own.as_deref()
            && let Some(binary) = upgraded_binary(id)
        {
            let _ = Command::new(&binary).args(["worker", "timer"]).exec();
        }
    };
    while let Some(config) = load(&path)? {
        let items = workers(&config)?;
        if items.is_empty() || config["owner"] != *bot {
            break;
        }
        maybe_upgrade();
        let fast = sample(&directory, &config, &items).unwrap_or(false);
        let ticks = if fast { 1 } else { 60 };
        for _ in 0..ticks {
            std::thread::sleep(Duration::from_secs(2));
            maybe_upgrade();
            if load(&path)?.as_ref() != Some(&config) {
                break;
            }
        }
    }
    Ok(json!({}))
}
