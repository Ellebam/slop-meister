use super::{Result, text};
use crate::receive::snapshot::{millis, now, rank};
use base64::prelude::*;
use regex::Regex;
use rustix::fs::OFlags;
use serde_json::{Value, json};
use slop_core::api::hex;
use slop_transcripts::api::{Usage, activity};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::LazyLock,
};

static MODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^Mode:\s*(spine|freeform)\s*$").unwrap());

pub(super) fn small(path: &Path, limit: usize, private: bool) -> Result<Vec<u8>> {
    if !path.is_absolute() || path.canonicalize()? != path {
        return Err("path".into());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != rustix::process::getuid().as_raw()
        || private && meta.mode() & 0o077 != 0
        || meta.len() > limit as u64
    {
        return Err("file".into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err("size".into());
    }
    Ok(bytes)
}
fn digest(s: &str) -> String {
    hex::sha256(s.as_bytes())
}

/// The folder in which the launcher keeps the state of a workspace.
fn config(home: &Path, workspace: &Path) -> Result<PathBuf> {
    let git = workspace.join(".git");
    let dir = if git.is_file() {
        let value = String::from_utf8(small(&git, 4096, false)?)?;
        PathBuf::from(value.trim().strip_prefix("gitdir: ").ok_or("gitdir")?)
            .join("slopmeister-config")
    } else if git.is_dir() {
        git.join("slopmeister-config")
    } else {
        workspace.join(".slopmeister-config")
    };
    if !dir.starts_with(home) {
        return Err("root".into());
    }
    Ok(dir)
}

/// Whether a question for one more review can be open. Only the second review of a stage asks it,
/// and a delivery takes it back. The board itself says whether it is open.
pub(super) fn reviewed(home: &Path, workspace: &Path) -> bool {
    let read = || -> Result<Vec<Value>> {
        if !workspace.starts_with(home) || workspace.canonicalize()? != workspace {
            return Err("workspace".into());
        }
        let file = config(home, workspace)?.join("stages.json");
        Ok(serde_json::from_slice(&small(&file, 65536, true)?)?)
    };
    let gates = read().unwrap_or_default();
    let names: Vec<_> = gates.iter().map(|gate| text(&gate["name"])).collect();
    let last = names.iter().rposition(|name| *name == "deliver");
    names[last.map_or(0, |at| at + 1)..].iter().any(|name| {
        matches!(*name, "plan_review" | "support_review" | "end_review")
            && names.iter().filter(|other| other == &name).count() > 1
    })
}

pub(super) fn metadata(home: &Path, workspace: &Path, s: &mut Value) -> Result<()> {
    let dir = config(home, workspace)?;
    let state: Value = serde_json::from_slice(&small(&dir.join("state.json"), 65536, true)?)?;
    if state["workspace"] != workspace.to_str().unwrap_or("")
        && state["worktree"] != workspace.to_str().unwrap_or("")
    {
        return Err("workspace".into());
    }
    let plot = text(&state["plot"]);
    if crate::receive::handle(plot) {
        s["plot"] = plot.into()
    }
    let route = text(&state["manager_run"]);
    // A route without a host names a manager on this one.
    if let Some(manager) = route.strip_prefix("bot:") {
        s["manager"] = manager.into();
        s["managerHost"] = s["host"].clone()
    } else if let Some((host, manager)) = route.split_once(":bot:") {
        s["manager"] = manager.into();
        s["managerHost"] = host.into()
    }
    if let Some((root, _)) = dir.to_str().unwrap_or("").split_once("/.git/") {
        s["projectId"] = format!("{}:project:{}", text(&s["host"]), &digest(root)[..20]).into();
        s["project"] = Path::new(root)
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or("")
            .into();
    }
    if let Ok(bytes) = small(&dir.join("stages.json"), 65536, true) {
        let gates: Value = serde_json::from_slice(&bytes)?;
        // The furthest gate says the step, so a repeated one does not move it back.
        for gate in gates.as_array().into_iter().flatten() {
            let stage = json!(match text(&gate["name"]) {
                "plan_review_failed" => "plan-review",
                // slop writes a review when it ends, so the worker builds after the plan review.
                "plan_review" => "implement",
                "proof" => "proof",
                "deliver" => "ship",
                "support_review" | "support_review_failed" | "end_review" | "end_review_failed" =>
                    "diff-review",
                _ => continue,
            });
            let at = &gate["last_transition_at"];
            if at.as_u64().is_some_and(|n| n > 0) && rank(&stage) > rank(&s["stage"]) {
                s["stage"] = stage;
                s["stepStartedAt"] = at.clone();
            }
        }
        if s["stage"].is_string() {
            s["rounds"] = gates[gates.as_array().map_or(0, Vec::len) - 1]["round"].clone()
        }
    }
    Ok(())
}

pub(super) fn binding(home: &Path, workspace: &Path) -> Result<Value> {
    let path = workspace.to_str().ok_or("workspace")?;
    let key = format!("{}.json", digest(path));
    let current = home.join(".local/state/slop/launch").join(&key);
    let file = match current.symlink_metadata() {
        Ok(_) => current,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            home.join(".local/state/slopmeister/launch").join(key)
        }
        Err(e) => return Err(e.into()),
    };
    let binding: Value = serde_json::from_slice(&small(&file, 16384, true)?)?;
    if binding["state"] != "confirmed"
        || binding["workspace"] != path
        || !slop_core::api::validate::is_uuid_lower(text(&binding["session_id"]))
    {
        return Err("identity".into());
    }
    Ok(binding)
}

fn prompt(v: &Value) -> String {
    match v {
        Value::Array(blocks) => blocks
            .iter()
            .map(|b| text(&b["text"]))
            .collect::<Vec<_>>()
            .join("\n"),
        v => text(v).to_owned(),
    }
}

/// The mode that the first prompt of a session declares, or nothing while the file holds no answer yet.
fn mode(file: &Path) -> Option<String> {
    const HEAD: u64 = 384 * 1024;
    let mut input = BufReader::new(fs::File::open(file).ok()?.take(HEAD));
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line).ok()? > 0 {
        let row: Value = serde_json::from_slice(&line).unwrap_or_default();
        line.clear();
        let payload = &row["payload"];
        let (body, last) = match text(&row["type"]) {
            "assistant" | "PLANNER_RESPONSE" => return Some(String::new()),
            "USER_INPUT" => (&row["content"], true),
            "user" if row["isMeta"] != true => (&row["message"]["content"], true),
            "event_msg" if payload["type"] == "user_message" => (&payload["message"], false),
            "response_item" if payload["role"] == "assistant" => return Some(String::new()),
            // Codex writes its own user messages before the first prompt.
            "response_item" if payload["role"] == "user" => (&payload["content"], false),
            _ => continue,
        };
        let body = prompt(body);
        if let Some(found) = MODE.captures(&body) {
            return Some(found[1].to_lowercase());
        }
        if last && !body.trim().is_empty() {
            return Some(String::new());
        }
    }
    (input.get_ref().limit() == 0).then(String::new)
}

pub(super) const SIGNALS: &str = ".local/state/slopmeister/prompt-signals";

/// The permission hook writes one small private file for each Claude session.
fn waiting(home: &Path, session: &str) -> bool {
    let file = home.join(SIGNALS).join(format!("claude-{session}.json"));
    small(&file, 1024, true)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|v| {
            v["session_id"] == session && v["tool"] == "claude" && v["state"] == "waiting"
        })
}

pub(super) fn total(u: &Usage) -> u64 {
    [u.input, u.output, u.cache_read, u.cache_write]
        .into_iter()
        .flatten()
        .fold(0, u64::saturating_add)
}

#[derive(Default)]
pub(super) struct Pass {
    pub bytes: usize,
    pub unavailable: usize,
    pub gaps: usize,
    pub cursors: Value,
    pub events: Vec<Value>,
    files: std::collections::HashMap<String, PathBuf>,
    indexed: std::collections::HashSet<PathBuf>,
    visited: usize,
}
impl Pass {
    fn index(&mut self, root: &Path, depth: u8) {
        if depth == 0 || self.visited >= 30000 || root.canonicalize().ok().as_deref() != Some(root)
        {
            return;
        }
        let Ok(entries) = root.read_dir() else { return };
        for entry in entries.flatten() {
            if self.visited >= 30000 {
                return;
            }
            self.visited += 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                self.index(&entry.path(), depth - 1)
            } else if kind.is_file()
                && let Some(file) = entry
                    .file_name()
                    .to_str()
                    .and_then(|n| n.strip_suffix(".jsonl"))
                && let Some(id) = file.get(file.len().saturating_sub(36)..)
                && id.len() == 36
            {
                self.files.insert(id.to_owned(), entry.path());
            }
        }
    }
    pub(super) fn native(
        &mut self,
        home: &Path,
        path: &str,
        s: &mut Value,
        previous: &Value,
    ) -> Result<()> {
        let workspace = Path::new(path);
        if !workspace.starts_with(home) || workspace.canonicalize()? != workspace {
            return Err("workspace".into());
        }
        let _ = metadata(home, workspace, s);
        let binding = binding(home, workspace)?;
        let key = text(&binding["session_id"]);
        if previous[key].is_object() {
            self.cursors[key] = previous[key].clone();
        }
        let tool = text(&binding["tool"]);
        if super::tool(tool) != s["tool"] {
            // The launcher recorded one session for this workspace. An agent of another tool has no record.
            for key in ["stage", "stepStartedAt", "rounds"] {
                s[key] = Value::Null
            }
            return Ok(());
        }
        let root = match tool {
            "codex" => ".codex/sessions",
            "claude" => ".claude/projects",
            "agy" => ".gemini/antigravity-cli/brain",
            _ => return Err("tool".into()),
        };
        let root = home.join(root);
        let file = if tool == "agy" {
            root.join(key)
                .join(".system_generated/logs/transcript.jsonl")
        } else {
            if self.indexed.insert(root.clone()) {
                self.index(&root, 5)
            }
            self.files
                .get(key)
                .filter(|p| p.starts_with(&root))
                .ok_or("session")?
                .clone()
        };
        let old = &previous[key];
        let cursor = BASE64_STANDARD.decode(text(&old["cursor"]))?;
        let limit = (8 * 1024 * 1024usize).saturating_sub(self.bytes);
        let vault = std::env::var_os("SLOPMEISTER_VAULT")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".slopmeister/vault"));
        let a = activity(&file, &cursor, limit, &vault).map_err(|_| "transcript")?;
        self.bytes += a.bytes;
        self.gaps += usize::from(a.batch.truncated);
        let f = a.facts;
        let mut saved = old.clone();
        if saved.is_null() {
            saved = json!({})
        }
        saved["cursor"] = BASE64_STANDARD.encode(a.batch.cursor).into();
        if !f.turn.is_empty() {
            saved["turn"] = f.turn.into()
        }
        if !f.model.is_empty() {
            saved["model"] = f.model.into()
        }
        if let Some((done, total)) = f.todo {
            saved["todoDone"] = done.into();
            saved["todoTotal"] = total.into()
        }
        if saved["startedAt"].is_null() {
            saved["startedAt"] = json!(millis(&f.started.into()).map(|n| (n + 500) / 1000))
        }
        if !f.last.is_empty() {
            saved["at"] = json!(millis(&f.last.into()))
        }
        if saved["mode"].is_null() {
            saved["mode"] = json!(mode(&file))
        }
        if !text(&saved["mode"]).is_empty() {
            s["mode"] = saved["mode"].clone()
        }
        s["nativeId"] = key.into();
        for k in ["turn", "model", "todoDone", "todoTotal", "startedAt"] {
            s[k] = saved[k].clone()
        }
        if s["turn"] == "open" && saved["at"].as_i64().is_some_and(|t| now() - t > 300000) {
            s["turn"] = "quiet".into()
        }
        if tool == "claude" && waiting(home, key) {
            s["turn"] = "approval".into()
        }
        let tokens = total(&a.batch.usage);
        if tokens > 0 {
            s["tokenUse"][if tool == "agy" { "antigravity" } else { tool }] = tokens.into()
        }
        let host = text(&s["host"]);
        let sender = text(&s["id"]);
        for (i, e) in f.events.into_iter().enumerate() {
            let receiver = match e.kind {
                "model call" => format!("{host}:model"),
                "vault read" | "vault edit" => format!("{host}:vault"),
                "file read" | "file edit" => format!("{sender}:workspace"),
                "external tool" => format!("{host}:tool:web"),
                _ => host.to_owned(),
            };
            self.events.push(json!({"id":format!("{sender}:{}:{i}",e.offset),"kind":e.kind,"rawType":e.raw,"sender":sender,"receiver":receiver,"status":e.status,"time":e.at,"tokens":e.tokens,"program":e.program,"exitCode":e.exit,"model":s["model"]}));
        }
        self.cursors[key] = saved;
        Ok(())
    }
}
