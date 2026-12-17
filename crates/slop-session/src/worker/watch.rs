use super::{
    LIMIT, ORPHAN, ci, now, observe,
    progress::{Member, Progress},
    reminder, valid,
};
use crate::{
    launch::{pin::Pin, watch::owner},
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
    if items.len() > LIMIT
        || items.iter().any(|w| {
            !valid(&w.workspace)
                || !crate::plots::name(&w.host)
                || w.host.len() > 64
                || !keys.insert((&w.host, &w.workspace))
                || w.nudged > t
                || w.since > t
                || !w.session.is_empty() && !validate::is_uuid_lower(&w.session)
        })
    {
        return Err("invalid watch member".into());
    }
    Ok(items)
}
pub(super) fn arm(m: &ArgMatches) -> Result<Value, String> {
    let bot = owner(m.get_one::<String>("run").ok_or("missing manager")?)?;
    let directory = dir()?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&directory)
        .map_err(|_| "watch directory unavailable")?;
    private(&directory)?;
    let lock = Lock::acquire(&directory.join("control")).map_err(|_| "watch busy")?;
    let config = directory.join("roster.json");
    let old = load(&config)?.unwrap_or_default();
    let same = old["owner"] == bot;
    let rows = old["workers"].as_array();
    let args: Vec<_> = m
        .get_many::<String>("member")
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    let mut items = vec![];
    for group in args.chunks(4) {
        let [host, path, id, n] = group else {
            return Err("invalid member".into());
        };
        let session = if *id == "none" {
            ""
        } else if id.is_empty() {
            return Err("empty session".into());
        } else {
            id
        };
        let stamp = n.parse::<u64>().map_err(|_| "invalid nudge")?;
        let mut item = Member {
            host: host.to_string(),
            workspace: path.to_string(),
            session: session.into(),
            nudged: stamp,
            since: now(),
        };
        if same
            && let Some(s) = rows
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
    }
    save(&config, &roster)?;
    drop(lock);
    if !items.is_empty() {
        ensure()?;
    }
    Ok(json!({"watch":if items.is_empty(){"stopped"}else{"armed"},"active":items.len()}))
}

fn lease(directory: &Path, bot: &Value) -> Result<PathBuf, String> {
    let id = bot["handle"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
        .ok_or("invalid bot chat")?;
    Ok(directory.join(format!("timer-{id}")))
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
    let Some(config) = load(&directory.join("roster.json"))? else {
        return Ok(json!({"watch":"idle","active":0}));
    };
    let n = workers(&config)?.len();
    if n == 0 {
        return Ok(json!({"watch":"idle","active":0}));
    }
    let bot = &config["owner"];
    let path = lease(&directory, bot)?;
    if bot["workspace"] != json!(directory.parent().unwrap().parent().unwrap())
        || env::var("ORCA_AGENT_SESSION_ID").is_ok_and(|v| bot["handle"] != v)
    {
        return Ok(json!({"watch":"skipped","active":0}));
    }
    match Lock::acquire(&path) {
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
            return Ok(json!({"watch":"alive","active":n}));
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
            return Ok(json!({"watch":"restarted","active":n}));
        }
        if child.try_wait().map_err(|_| "timer unavailable")?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err("timer did not acquire its lease".into())
}
fn sample(dir: &Path, config: &Value, items: &[Member]) -> Result<bool, String> {
    let file = dir.join("stalls.json");
    let previous = load(&file)?.unwrap_or_else(|| json!({"workers":[]}));
    let saved = previous["workers"]
        .as_array()
        .ok_or("invalid saved stalls")?;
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
    let mut ci_data: Vec<Option<(ci::Target, Vec<ci::Run>)>> = Vec::with_capacity(items.len());
    for w in items {
        let mut candidates = rows.get(&w.host).into_iter().flatten().filter(|r| {
            r["workspace"] == w.workspace && (r["live"] == true || r["state"] == ORPHAN)
        });
        let matched = candidates.next().filter(|r| {
            candidates.next().is_none()
                && r["orcaSessionId"] == w.session
                && (r["state"] == ORPHAN) == w.session.is_empty()
                && r["activityRead"] == true
        });
        let entry = matched
            .and_then(|r| ci::Target::from_value(&r["ci"]))
            .and_then(|target| {
                ci::observe(&target, probe_deadline)
                    .ok()
                    .map(|runs| (target, runs))
            });
        ci_data.push(entry);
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
    let mut progress = Vec::new();
    let mut due = vec![];
    let mut ci_actions: Vec<(usize, ci::Action)> = Vec::new();
    let mut ci_alert_runs: Vec<(usize, Vec<u64>)> = Vec::new();
    let mut ci_clear: Vec<Member> = Vec::new();
    let mut fast_tick = false;
    let t = now();
    for (idx, w) in items.iter().enumerate() {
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
        let mut candidates = rows.get(&w.host).into_iter().flatten().filter(|r| {
            r["workspace"] == w.workspace && (r["live"] == true || r["state"] == ORPHAN)
        });
        let unknown = json!({"state":"unknown"});
        let row = candidates
            .next()
            .filter(|r| {
                candidates.next().is_none()
                    && r["orcaSessionId"] == w.session
                    && (r["state"] == ORPHAN) == w.session.is_empty()
            })
            .unwrap_or(&unknown);
        if let Some(item) = p.review(w, row, t) {
            due.push((progress.len(), item))
        }
        if let Some(action) = p.stall(w, row, t) {
            due.push((progress.len(), w.item(action)))
        }
        if let Some((target, runs)) = &ci_data[idx] {
            let decision = p.ci(w, target, runs, t);
            let slot = progress.len();
            for action in decision.actions {
                ci_actions.push((slot, action));
            }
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
    let persist = |entries: &[Progress]| {
        let current = json!({"workers":items.iter().zip(entries).map(|(w,p)|p.record(w)).collect::<Vec<_>>()});
        if current != previous {
            save(&file, &current)?
        }
        Ok::<(), String>(())
    };
    let mut is_owner: Option<bool> = None;
    let mut check_owner = || -> Result<bool, String> {
        if let Some(v) = is_owner {
            return Ok(v);
        }
        let v = owner(run)? == config["owner"];
        is_owner = Some(v);
        Ok(v)
    };
    if !ci_actions.is_empty() && !check_owner()? {
        return Ok(false);
    }
    if !ci_clear.is_empty() && check_owner()? {
        reminder::clear_ci(dir, &ci_clear)?;
    }
    if !due.is_empty() && check_owner()? {
        for (index, item) in &mut due {
            if item["review"] != "escalate" {
                continue;
            }
            let i = *index;
            let key = hash(
                json!([items[i], progress[i].last_wake()])
                    .to_string()
                    .as_bytes(),
            );
            item["reference"] = key[..16].into();
            let pending = progress[i].board.is_some();
            if !pending {
                progress[i].board = Some(json!({"pending":true}));
                persist(&progress)?;
            }
            if progress[i]
                .board
                .as_ref()
                .is_some_and(|v| v["pending"] == true)
            {
                match crate::board::escalate(run, &key[..16], pending) {
                    Ok(receipt) => progress[i].board = Some(receipt),
                    Err("uncertain_mutation") => return Err("board escalation unconfirmed".into()),
                    Err(_) => {
                        progress[i].board = None;
                        persist(&progress)?;
                        return Err("board unavailable".into());
                    }
                }
                persist(&progress)?;
            }
            item["board"] = progress[i].board.clone().unwrap();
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
    // Persist before executing CI writes so a crash after cancel/rerun cannot loop.
    persist(&progress)?;
    drop(guard);
    let mut unsent_cancels: Vec<(usize, String, u64)> = Vec::new();
    let mut sent_any_cancel = false;
    if !ci_actions.is_empty() {
        let write_deadline = Instant::now() + Duration::from_secs(30);
        for (slot, action) in &ci_actions {
            let outcome = ci::execute(action, write_deadline);
            if let ci::Action::Cancel { target, run_id } = action {
                match outcome {
                    ci::Outcome::NotSent => {
                        unsent_cancels.push((*slot, target.head.clone(), *run_id));
                    }
                    ci::Outcome::SentOrUncertain => {
                        sent_any_cancel = true;
                    }
                }
            }
        }
    }
    if !unsent_cancels.is_empty() {
        let _guard = Lock::acquire(&dir.join("control")).map_err(|_| "watch busy")?;
        if load(&dir.join("roster.json"))?.as_ref() == Some(config) {
            for (slot, head, run_id) in &unsent_cancels {
                progress[*slot].clear_unsent_cancel(head, *run_id);
            }
            let current = json!({"workers":items.iter().zip(&progress).map(|(w,p)|p.record(w)).collect::<Vec<_>>()});
            save(&file, &current)?;
        }
        if !sent_any_cancel {
            fast_tick = false;
        }
    }
    Ok(fast_tick)
}

pub(super) fn timer() -> Result<Value, String> {
    let directory = dir()?;
    private(&directory)?;
    let path = directory.join("roster.json");
    let initial = load(&path)?.ok_or("no watch roster")?;
    let bot = &initial["owner"];
    let file = lease(&directory, bot)?;
    if bot["workspace"] != json!(directory.parent().unwrap().parent().unwrap())
        || bot["handle"] != env::var("ORCA_AGENT_SESSION_ID").map_err(|_| "missing bot chat")?
    {
        return Err("different watch owner".into());
    }
    let _lease = Lock::acquire(&file).map_err(|_| "timer already running")?;
    while let Some(config) = load(&path)? {
        let items = workers(&config)?;
        if items.is_empty() || config["owner"] != *bot {
            break;
        }
        let fast = sample(&directory, &config, &items).unwrap_or(false);
        let ticks = if fast { 1 } else { 60 };
        for _ in 0..ticks {
            std::thread::sleep(Duration::from_secs(2));
            if load(&path)?.as_ref() != Some(&config) {
                break;
            }
        }
    }
    Ok(json!({}))
}
