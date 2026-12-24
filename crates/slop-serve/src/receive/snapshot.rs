use super::{host, platform};
use crate::board::Result;
use base64::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use slop_core::api::hex;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const MAX: u64 = 9_007_199_254_740_991;
const TIME: u64 = 100_000_000_000;
pub(crate) const STAGES: &str = "resume frame answer plan-review implement proof test-guide tester ship diff-review fix-pass accept finalize";

/// How far a stage is. No stage is less than any.
pub(crate) fn rank(stage: &Value) -> Option<usize> {
    STAGES.split_whitespace().position(|k| stage == k)
}
pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub(super) fn word<'a>(v: &'a Value, words: &str) -> &'a str {
    words
        .split('|')
        .find(|s| *s == text(v))
        .map(|_| text(v))
        .unwrap_or("")
}
fn label(v: &Value) -> String {
    text(v)
        .chars()
        .take(200)
        .map(|c| if c.is_ascii_control() { ' ' } else { c })
        .collect()
}
pub(super) fn id(s: &str) -> &str {
    if s.len() <= 240
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_:.-".contains(&c))
    {
        s
    } else {
        ""
    }
}
/// A Git branch name that is safe to compare. Anything else becomes empty and matches nothing.
pub(super) fn branch(s: &str) -> &str {
    if s.len() <= 240 && !s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        s
    } else {
        ""
    }
}
fn name(s: &str) -> bool {
    s.len() <= 128
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && !s.contains(':')
        && !id(s).is_empty()
}
fn prefix<'a>(s: &'a str, node: &str) -> Result<&'a str> {
    id(s)
        .strip_prefix(node)
        .filter(|tail| tail.starts_with(':'))
        .map(|_| s)
        .ok_or("endpoint".into())
}
fn rows(v: &Value, limit: usize) -> Result<&[Value]> {
    v.as_array()
        .filter(|a| a.len() <= limit)
        .map(Vec::as_slice)
        .ok_or("rows".into())
}
fn whole(v: &Value, max: u64) -> Option<u64> {
    v.as_u64().filter(|n| *n <= max)
}
fn number(v: &Value, max: u64) -> &Value {
    if v.as_f64().is_some_and(|n| (0.0..=max as f64).contains(&n)) {
        v
    } else {
        &Value::Null
    }
}
pub(crate) fn millis(v: &Value) -> Option<i64> {
    Some(
        (OffsetDateTime::parse(text(v), &Rfc3339)
            .ok()?
            .unix_timestamp_nanos()
            / 1_000_000) as i64,
    )
}
pub(crate) fn iso(ms: i64) -> Option<String> {
    let d = OffsetDateTime::from_unix_timestamp_nanos(ms as i128 * 1_000_000).ok()?;
    Some(format!(
        "{}T{:02}:{:02}:{:02}.{:03}Z",
        d.date(),
        d.hour(),
        d.minute(),
        d.second(),
        d.millisecond()
    ))
}
pub(super) fn stamp(v: &Value) -> Option<String> {
    millis(v).and_then(iso)
}
pub(crate) fn now() -> i64 {
    (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}

fn icon_revision(value: &str) -> Option<String> {
    if value.len() > 43692 {
        return None;
    }
    let bytes = BASE64_STANDARD.decode(value).ok()?;
    if bytes.len() > 32768
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.get(12..16)? != b"IHDR"
    {
        return None;
    }
    for side in bytes.get(16..24)?.as_chunks::<4>().0 {
        if !(1..=256).contains(&u32::from_be_bytes(*side)) {
            return None;
        }
    }
    Some(hex::encode(&Sha256::digest(bytes)[..6]))
}

fn session(s: &Value, node: &str, previous: &Value) -> Result<Value> {
    let key = prefix(text(&s["id"]), node)?;
    if s["host"] != node {
        return Err("host".into());
    }
    let manager = text(&s["manager"]);
    let mh = text(&s["managerHost"]);
    let mut out = json!({"id":key,"host":node,"manager":if name(manager){manager}else{""},
        "managerHost":if host(mh){mh}else{""},"turn":word(&s["turn"],"open|quiet|ended|asks|approval"),
        "state":word(&s["state"],"working|waiting|done"),
        "stage":rank(&s["stage"]).map(|_|text(&s["stage"])).unwrap_or_default(),
        "rounds":whole(&s["rounds"],1000),"todoDone":null,"todoTotal":null});
    for k in [
        "name", "tool", "role", "status", "plot", "mode", "model", "metadata",
    ] {
        out[k] = json!(label(&s[k]))
    }
    // An empty branch says that there is none. A missing one says that this computer does not send it.
    if let Some(b) = s["branch"].as_str() {
        out["branch"] = branch(b).into()
    }
    for k in ["workspaceId", "projectId", "plotId"] {
        out[k] = json!(id(text(&s[k])))
    }
    for k in ["stepStartedAt", "startedAt"] {
        out[k] = json!(whole(&s[k], TIME))
    }
    if let Some(total @ 1..) = whole(&s["todoTotal"], 200)
        && let Some(done) = whole(&s["todoDone"], total)
    {
        out["todoTotal"] = total.into();
        out["todoDone"] = done.into();
    }
    for k in ["claude", "codex", "antigravity"] {
        if let Some(n @ 1..) = whole(&s["tokenUse"][k], 1_000_000_000_000) {
            out["tokenUse"][k] = n.into()
        }
    }
    if key[node.len()..].starts_with(":bot:") {
        let bot = text(&s["botId"]);
        if !bot.is_empty()
            && bot.len() <= 128
            && bot != "access-request"
            && bot
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            out["botId"] = bot.into()
        }
        if let Some(rev) = icon_revision(text(&s["icon"])) {
            out["iconRevision"] = rev.into();
            out["icon"] = s["icon"].clone()
        } else if s.get("icon").is_none()
            && s["iconRevision"].is_string()
            && let Some(old) = previous["sessions"].as_array().and_then(|a| {
                a.iter()
                    .find(|p| p["id"] == key && p["iconRevision"] == s["iconRevision"])
            })
        {
            out["iconRevision"] = old["iconRevision"].clone();
            out["icon"] = old["icon"].clone();
        }
    }
    Ok(out)
}

fn event(e: &Value, node: &str) -> Result<Value> {
    let kind = word(
        &e["kind"],
        "launch|message|dispatch|plan answer|pull request|finished|request|command|vault read|vault edit|file read|file edit|external tool|model call|subagent|tool|session start|session end",
    );
    if kind.is_empty() {
        return Err("kind".into());
    }
    let key = prefix(text(&e["id"]), node)?;
    let source = id(text(&e["sourceId"]));
    let target = text(&e["receiver"]);
    let raw = word(
        &e["rawType"],
        "status|dispatch|worker_done|merge_ready|escalation|handoff|decision_gate|question|heartbeat|launch|dispatch-request|plan-answer|pull-request|finished|done|CommandExecution|FileChange|Extension|tool_use|tool_result|usage|token_count|planner_response|process",
    );
    let status = word(
        &e["status"],
        "observed|requested|running|completed|failed|reported",
    );
    let provenance = match kind {
        "session start" | "session end" => {
            "Terminal inventory compared with the one before; why a session ended is not observed"
        }
        "model call" => "Native usage record; token count only, private payload omitted",
        "vault read" if raw == "CommandExecution" => {
            "Runtime read classification in an executed command; file-level outcome unavailable, private payload omitted"
        }
        "message" | "dispatch" | "plan answer" | "request" | "finished" | "pull request"
        | "launch" => "Orca message metadata; reported event, not independent outcome proof",
        _ => "Typed native event; reported status, private payload omitted",
    };
    let mut subject = kind.to_string();
    subject[..1].make_ascii_uppercase();
    let mut out = json!({"id":key,"sourceId":if source.is_empty(){key}else{source},"host":node,
        "sender":prefix(text(&e["sender"]),node)?,"receiver":if target==node{node}else{prefix(target,node)?},
        "kind":kind,"subject":subject,"exitCode":whole(&e["exitCode"],255),
        "rawType":if raw.is_empty(){"unreported"}else{raw},"status":if status.is_empty(){"reported"}else{status},
        "time":stamp(&e["time"]),"observedAt":stamp(&e["observedAt"]),"provenance":provenance,
        "github":kind=="command" && e["github"]==true,"tokens":null});
    for (field, applies, allowed) in [
        (
            "program",
            true,
            "bash|zsh|sh|node|python|python3|go|git|task|rg|cat|sed|ssh|curl|gh|op|npm|uv|slopmeister|claude|codex|agy|pytest",
        ),
        (
            "step",
            kind == "command",
            "merge|pull request|push|remove worktree|delete branch|vault commit",
        ),
        (
            "fileClass",
            matches!(kind, "file read" | "file edit"),
            "code|test|document|config|data|image",
        ),
        ("reason", kind == "session end", "harvest"),
    ] {
        let v = word(&e[field], allowed);
        out[field] = json!((applies && !v.is_empty()).then_some(v));
    }
    if kind == "model call" {
        out["tokens"] = json!(whole(&e["tokens"], 1_000_000_000));
        let m = text(&e["model"]);
        if name(m)
            && m.len() <= 64
            && !m.contains('_')
            && !m.bytes().any(|b| b.is_ascii_uppercase())
        {
            out["model"] = m.into()
        }
    }
    Ok(out)
}

fn finished(f: &Value) -> Result<Value> {
    if f["status"] != "read" {
        return Ok(
            json!({"status":if f["status"]=="unavailable"{"unavailable"}else{"off"},"tasks":[]}),
        );
    }
    let mut tasks = Vec::new();
    for task in rows(&f["tasks"], 200)? {
        if word(&task["tool"], "Claude Code|Codex|Antigravity").is_empty()
            || ["start", "end", "seconds"]
                .iter()
                .any(|k| whole(&task[k], TIME).is_none())
            || task["start"].as_u64() > task["end"].as_u64()
            || ["name", "project"].iter().any(|k| {
                task.get(k).is_none()
                    || !(task[k].is_null()
                        || name(text(&task[k]))
                        || *k == "project" && task[k] == "")
            })
        {
            return Ok(json!({"status":"unavailable","tasks":[]}));
        }
        let mut row = json!({"earlier":task["earlier"]==true});
        for k in ["name", "tool", "project", "start", "end", "seconds"] {
            row[k] = task[k].clone()
        }
        tasks.push(row)
    }
    Ok(json!({"status":"read","tasks":tasks}))
}

pub(crate) fn project(input: &Value, node: &str, previous: &Value) -> Result<Value> {
    let h = &input["host"];
    if !host(node)
        || input["version"] != 2
        || h["id"] != node
        || id(text(&input["epoch"])).is_empty()
        || whole(&input["sequence"], MAX).is_none()
    {
        return Err("identity".into());
    }
    let mut sessions = Vec::new();
    for s in rows(&input["sessions"], 200)? {
        sessions.push(session(s, node, previous)?)
    }
    let mut contexts = Vec::new();
    for c in rows(&input["contexts"], 200)? {
        let kind = word(&c["kind"], "workspace|project|plot|vault|tool");
        if kind.is_empty() {
            return Err("context".into());
        }
        let mut agents = Vec::new();
        for a in rows(&c["agents"], 200)? {
            agents.push(prefix(text(a), node)?)
        }
        contexts.push(
            json!({"id":prefix(text(&c["id"]),node)?,"host":node,"kind":kind,
            "name":label(&c["name"]),"parent":id(text(&c["parent"])),"agents":agents,
            "availability":if c["availability"]=="unavailable"{"unavailable"}else{"observed"}}),
        )
    }
    let mut events = Vec::new();
    for e in rows(&input["events"], 1000)? {
        events.push(event(e, node)?)
    }
    let mut aliases = json!({});
    if let Some(map) = input["aliases"].as_object() {
        for (k, v) in map.iter().take(200) {
            aliases[prefix(k, node)?] = prefix(text(v), node)?.into()
        }
    }
    let mut sources = json!({});
    for k in ["terminals", "runs", "inbox"] {
        sources[k] = json!(h["sources"][k] == true)
    }
    let live = h["status"] == "live" && sources.as_object().unwrap().values().all(|v| v == true);
    let mut activity = json!({});
    for k in ["gaps", "unavailable", "dropped", "bytesRead"] {
        activity[k] = number(&h["activity"][k], MAX).clone()
    }
    let r = &h["resources"];
    let load: Vec<_> = r["load"]
        .as_array()
        .into_iter()
        .flatten()
        .take(3)
        .map(|n| number(n, MAX))
        .collect();
    let progress = word(&h["progress"]["status"], "read|kept|unavailable");
    let rev = text(&h["revision"]);
    let mut result = json!({"version":2,"epoch":input["epoch"],"sequence":input["sequence"],
        "sessions":sessions,"contexts":contexts,"events":events,"aliases":aliases,
        "host":{"id":node,"status":if live{"live"}else{"partial"},"sampledAt":stamp(&h["sampledAt"]),"inventoryAt":stamp(&h["inventoryAt"]),
        "revision":if rev.len()==40 && rev.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()){rev}else{"unreleased"},
        "sources":sources,"coverage":"Latest local Orca inbox page and supported native events; arbitrary shell effects unavailable",
        "metadata":"Host-local delivered metadata","truncated":h["truncated"]==true,"gap":h["gap"]==true || sources["terminals"]!=true || sources["inbox"]!=true,
        "finished":finished(&h["finished"])?,"activity":activity,
        "resources":{"cpuPercent":number(&r["cpuPercent"],100),"memoryUsed":number(&r["memoryUsed"],MAX),"memoryTotal":number(&r["memoryTotal"],MAX),"load":load},
        "progress":{"status":if progress.is_empty(){"off"}else{progress},"sessions":number(&h["progress"]["sessions"],200)}}});
    if let Some(block) = platform::clean(&input["platform"]) {
        result["platform"] = block
    }
    if result["host"]["progress"]["sessions"].is_null() {
        result["host"]["progress"]["sessions"] = 0.into()
    }
    Ok(result)
}
