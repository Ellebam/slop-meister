use super::{NOTICE, STANDALONE, binary, evidence, terminal};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read},
    path::Path,
    process::Command,
    time::Instant,
};

fn delivered(prompt: &str, expected: &str) -> bool {
    prompt == expected || prompt.strip_suffix(NOTICE) == Some(expected)
}

/// The messages of the session that this launch made for the window. No other session counts.
fn messages(home: &Path, ws: &Path, id: &str, deadline: Instant) -> Option<Vec<Value>> {
    let mut cmd = Command::new(binary("opencode", home)?);
    cmd.current_dir(ws)
        .args(["session", "export", id, STANDALONE]);
    let timeout = deadline
        .checked_duration_since(Instant::now())?
        .min(std::time::Duration::from_secs(10));
    let out = slop_core::api::process::run(&mut cmd, timeout, 16 * 1024 * 1024).ok()?;
    if out.code != 0 {
        return None;
    }
    let mut data: Value = serde_json::from_slice(&out.stdout).ok()?;
    if data["info"]["location"]["directory"] != json!(ws) || data["info"]["id"] != id {
        return None;
    }
    match data["messages"].take() {
        Value::Array(messages) => Some(messages),
        _ => None,
    }
}

/// The answer to the kickoff, which must be the first prompt, or to the same kickoff sent again.
/// An answer to another prompt proves nothing, and one that still runs can end with an error.
fn opencode(messages: &[Value], text: &str) -> Option<Value> {
    let mut prompts = messages.iter().filter(|m| m["type"] == "user");
    if !delivered(prompts.next()?["text"].as_str()?, text) {
        return None;
    }
    let mut kickoff = false;
    let mut refused = None;
    let mut running = false;
    for message in messages {
        if message["type"] == "user" {
            kickoff = message["text"].as_str().is_some_and(|t| delivered(t, text));
            // An answer from before the kickoff was sent again can have stopped without an end.
            running &= !kickoff;
        } else if kickoff && message["type"] == "assistant" {
            if !message["error"].is_null() {
                refused = refused.or(Some(message));
            } else if message["time"]["completed"].is_number() {
                return Some(message.clone());
            } else {
                running = true;
            }
        }
    }
    refused.filter(|_| !running).cloned()
}

/// The kinds that OpenCode 2.4.5 gives to an error of a provider.
const KINDS: &[&str] = &[
    "provider.auth",
    "provider.budget-limit",
    "provider.chatgpt-limit",
    "provider.chatgpt-workspace-limit",
    "provider.content-filter",
    "provider.free-limit",
    "provider.go-limit",
    "provider.internal",
    "provider.invalid-output",
    "provider.invalid-request",
    "provider.model-budget-limit",
    "provider.no-route",
    "provider.quota",
    "provider.rate-limit",
    "provider.timeout",
    "provider.transport",
    "provider.unknown",
    "provider.unsupported-operation",
];

/// The model of an answer. An answer that is only an error of the provider is no worker at work.
/// The error can hold a part of the key, so only its number and a kind that OpenCode itself names are shown.
fn answered(answer: &Value) -> Result<Option<String>, String> {
    let error = &answer["error"];
    if !error.is_null() {
        let kind = KINDS.iter().find(|kind| error["type"] == **kind);
        return Err(format!(
            "the kickoff arrived, but the answer of the model ended with an error ({}, status {}). Check the key and the name of the model, see docs/opencode.md",
            kind.unwrap_or(&"unknown kind"),
            error["status"]
                .as_u64()
                .map_or("unknown".into(), |n| n.to_string()),
        ));
    }
    let model = &answer["model"];
    Ok(model["providerID"]
        .as_str()
        .zip(model["id"].as_str())
        .map(|(provider, id)| format!("{provider}/{id}")))
}

fn first(path: &Path, kind: &str) -> Option<Value> {
    let reader = BufReader::new(evidence(path).ok()?.take(16 * 1024 * 1024));
    for line in reader.lines() {
        let row: Value = serde_json::from_str(&line.ok()?).ok()?;
        if row["type"] == kind {
            return Some(row);
        }
    }
    None
}

fn agy(home: &Path, ws: &Path, after: u64, text: &str) -> Option<Vec<(String, String)>> {
    use rusqlite::{Connection, OpenFlags};
    let root = super::confirm::store_root(home, home.join(".gemini/antigravity-cli")).ok()?;
    let file = root.join("conversation_summaries.db");
    if file.canonicalize().ok()? != file || !file.is_file() {
        return None;
    }
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    db.busy_timeout(std::time::Duration::from_millis(100))
        .ok()?;
    let mut statement=db.prepare("SELECT conversation_id, workspace_uris FROM conversation_summaries WHERE unixepoch(last_modified_time)>=? LIMIT 257").ok()?;
    let since = i64::try_from(after / 1000).ok()?;
    let mut rows = statement.query([since]).ok()?;
    let uri = ws
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold("file://".to_owned(), |mut s, &b| {
            if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                s.push(b as char)
            } else {
                s.push_str(&format!("%{b:02X}"))
            }
            s
        });
    let mut found = Vec::new();
    let mut budget = 256u16;
    while let Some(row) = rows.next().ok()? {
        budget = budget.checked_sub(1)?;
        let paths: Vec<String> = serde_json::from_str(&row.get::<_, String>(1).ok()?).ok()?;
        if !paths.contains(&uri) {
            continue;
        }
        let id: String = row.get(0).ok()?;
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return None;
        }
        let logs = root.join("brain").join(&id).join(".system_generated/logs");
        let user = first(&logs.join("transcript_full.jsonl"), "USER_INPUT")?;
        let date = user["created_at"].as_str()?;
        let seconds: i64 = db
            .query_row("SELECT unixepoch(?)", [date], |r| r.get(0))
            .ok()?;
        if seconds < since {
            continue;
        }
        let (prompt, _) = user["content"]
            .as_str()?
            .strip_prefix("<USER_REQUEST>\n")?
            .rsplit_once("\n</USER_REQUEST>")?;
        if delivered(prompt, text) {
            let reply = first(&logs.join("transcript.jsonl"), "PLANNER_RESPONSE")?;
            found.push((id, reply["model"].as_str()?.to_string()));
        }
    }
    Some(found)
}

pub(super) enum Found {
    Proof(Value),
    /// The start creates the session empty, before the window sends the kickoff.
    Empty,
    Nothing,
}

pub(super) fn find(
    home: &Path,
    ws: &Path,
    start: &Value,
    text: &str,
    model: &str,
    deadline: Instant,
) -> Result<Found, String> {
    let after = start["time"].as_u64().ok_or("missing launch time")?;
    let tool = start["tool"].as_str().ok_or("missing native tool")?;
    let candidates = match tool {
        "agy" => agy(home, ws, after, text),
        "opencode" => {
            let id = start["session"].as_str().ok_or("missing session")?;
            let messages = messages(home, ws, id, deadline);
            if messages.as_ref().is_some_and(Vec::is_empty) {
                return Ok(Found::Empty);
            }
            match messages.and_then(|messages| opencode(&messages, text)) {
                Some(answer) => answered(&answer)?.map(|model| vec![(id.to_owned(), model)]),
                None => None,
            }
        }
        _ => return Err("unknown native store".into()),
    };
    let Some(found) = candidates else {
        return Ok(Found::Nothing);
    };
    let [(id, actual)] = found.as_slice() else {
        return if found.is_empty() {
            Ok(Found::Nothing)
        } else {
            Err("multiple matching native sessions".into())
        };
    };
    if actual.is_empty() || !model.is_empty() && actual != model {
        return Err(format!(
            "native model mismatch: requested {model:?}, but {tool} runs {actual:?}. {tool} may no longer offer the requested model"
        ));
    }
    let name = ws
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("invalid task name")?;
    // A native client may use a signed-in profile outside the private installation.
    let launcher = std::env::var_os("HOME").ok_or("missing HOME")?;
    let path =
        terminal::resolved_records(Path::new(&launcher))?.join(format!("{name}.{tool}.jsonl"));
    let user =
        json!({"sessionId":id,"cwd":ws,"type":"user","message":{"role":"user","content":text}});
    let response = json!({"sessionId":id,"cwd":ws,"type":"assistant","message":{"model":actual}});
    terminal::write(&path, &format!("{user}\n{response}\n"), 0o600)?;
    Ok(Found::Proof(json!({"session":id,"evidence":path})))
}

#[test]
fn only_a_finished_answer_to_the_kickoff_counts() {
    let user = |text: &str| json!({"type":"user","text":text});
    let answer = |n: u64| json!({"type":"assistant","n":n,"time":{"created":1,"completed":2}});
    let running = json!({"type":"assistant","time":{"created":1}});
    let refused = json!({"type":"assistant","n":9,"time":{"created":1,"completed":2},"error":{"type":"provider.auth"}});
    let (one, two) = (answer(1), answer(2));
    let (kickoff, other) = (user("Go."), user("Say hello."));
    let again = user(&format!("Go.{NOTICE}"));
    let cases = [
        (vec![&kickoff, &one, &two], Some(1)),
        (vec![&kickoff, &running], None),
        (vec![&kickoff], None),
        (vec![&other, &kickoff, &one], None),
        (vec![&kickoff, &refused], Some(9)),
        (vec![&kickoff, &refused, &other, &one], Some(9)),
        (vec![&kickoff, &refused, &again, &running], None),
        (vec![&kickoff, &running, &again, &refused], Some(9)),
        (vec![&kickoff, &refused, &again, &running, &other], None),
        (vec![&kickoff, &refused, &again, &one], Some(1)),
        (
            vec![&kickoff, &refused, &other, &one, &kickoff, &two],
            Some(2),
        ),
    ];
    for (messages, expected) in cases {
        let messages: Vec<Value> = messages.into_iter().cloned().collect();
        let found = opencode(&messages, "Go.").map(|m| m["n"].as_u64().unwrap());
        assert_eq!(found, expected, "{messages:?}");
    }
}

#[test]
fn a_refusal_shows_only_a_known_kind() {
    let shown = |kind: &str| answered(&json!({"error":{"type":kind,"status":401}})).unwrap_err();
    assert!(shown("provider.quota").contains("(provider.quota, status 401)"));
    let hidden = shown("SYNTHETIC-key-part");
    assert!(hidden.contains("(unknown kind, status 401)"), "{hidden}");
    assert!(!hidden.contains("SYNTHETIC"), "{hidden}");
}
