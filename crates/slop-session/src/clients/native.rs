use super::{NOTICE, binary, evidence, terminal};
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

fn opencode(
    home: &Path,
    ws: &Path,
    after: u64,
    text: &str,
    deadline: Instant,
) -> Option<Vec<(String, String)>> {
    let bin = binary("opencode", home)?;
    let read = |args: &[&str]| -> Option<Value> {
        let mut cmd = Command::new(&bin);
        cmd.current_dir(ws).args(args);
        let timeout = deadline
            .checked_duration_since(Instant::now())?
            .min(std::time::Duration::from_secs(10));
        let out = slop_core::api::process::run(&mut cmd, timeout, 16 * 1024 * 1024).ok()?;
        if out.code != 0 {
            return None;
        }
        serde_json::from_slice(&out.stdout).ok()
    };
    let sessions = read(&["session", "list", "--format", "json"])?;
    let mut found = Vec::new();
    let mut budget = 8u8;
    for row in sessions.as_array()? {
        if row["directory"] != json!(ws) || row["created"].as_u64()? < after {
            continue;
        }
        budget = budget.checked_sub(1)?;
        let id = row["id"].as_str()?;
        if id.starts_with('-')
            || id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return None;
        }
        let data = read(&["export", id])?;
        if data["info"]["directory"] != json!(ws) || data["info"]["id"] != id {
            return None;
        }
        let messages = data["messages"].as_array()?;
        let user = messages.iter().find(|m| m["info"]["role"] == "user")?;
        let prompt = user["parts"]
            .as_array()?
            .iter()
            .filter(|p| p["type"] == "text" && p["synthetic"] != true)
            .map(|p| p["text"].as_str())
            .collect::<Option<String>>()?;
        if delivered(&prompt, text) {
            let response = &messages.iter().find(|m| m["info"]["role"] == "assistant")?["info"];
            found.push((
                id.to_string(),
                format!(
                    "{}/{}",
                    response["providerID"].as_str()?,
                    response["modelID"].as_str()?
                ),
            ));
        }
    }
    Some(found)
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

// Orca runs agy under the existing login. Only read its history for a
// private live probe. Keep launcher receipts under the test home.
pub(super) fn agy_home(home: &Path, ws: &Path) -> Option<std::path::PathBuf> {
    use std::{env, os::unix::fs::MetadataExt, path::PathBuf};
    if env::var_os("SLOP_PROOF_HOME").as_deref() != Some(home.as_os_str())
        || !ws.starts_with(home)
        || !ws.file_name()?.to_str()?.starts_with("slopmeister-start-")
    {
        return Some(home.into());
    }
    let login = PathBuf::from(env::var_os("SLOP_PROOF_LOGIN_HOME")?);
    let meta = login.metadata().ok()?;
    (login.is_absolute()
        && login.canonicalize().ok()? == login
        && meta.is_dir()
        && meta.uid() == rustix::process::getuid().as_raw()
        && meta.mode() & 0o022 == 0)
        .then_some(login)
}

fn agy(home: &Path, ws: &Path, after: u64, text: &str) -> Option<Vec<(String, String)>> {
    use rusqlite::{Connection, OpenFlags};
    let root = agy_home(home, ws)?.join(".gemini/antigravity-cli");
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

pub(super) fn find(
    home: &Path,
    ws: &Path,
    start: &Value,
    text: &str,
    model: &str,
    deadline: Instant,
) -> Result<Option<Value>, String> {
    let after = start["time"].as_u64().ok_or("missing launch time")?;
    let tool = start["tool"].as_str().ok_or("missing native tool")?;
    let candidates = match tool {
        "agy" => agy(home, ws, after, text),
        "opencode" => opencode(home, ws, after, text, deadline),
        _ => return Err("unknown native store".into()),
    };
    let Some(found) = candidates else {
        return Ok(None);
    };
    let [(id, actual)] = found.as_slice() else {
        return if found.is_empty() {
            Ok(None)
        } else {
            Err("multiple matching native sessions".into())
        };
    };
    if actual.is_empty() || !model.is_empty() && actual != model {
        return Err("native model mismatch".into());
    }
    let name = ws
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("invalid task name")?;
    let path = terminal::records(home).join(format!("{name}.{tool}.jsonl"));
    let user =
        json!({"sessionId":id,"cwd":ws,"type":"user","message":{"role":"user","content":text}});
    let response = json!({"sessionId":id,"cwd":ws,"type":"assistant","message":{"model":actual}});
    terminal::write(&path, &format!("{user}\n{response}\n"), 0o600)?;
    Ok(Some(json!({"session":id,"evidence":path})))
}
