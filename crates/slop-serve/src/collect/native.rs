use super::{Result, text};
use crate::receive::snapshot::{millis, now};
use base64::prelude::*;
use rustix::fs::OFlags;
use serde_json::{Value, json};
use slop_core::api::hex;
use slop_transcripts::api::{Usage, activity};
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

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

pub(super) fn metadata(home: &Path, workspace: &Path, s: &mut Value) -> Result<()> {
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
    if matches!(text(&state["mode"]), "freeform" | "spine") {
        s["mode"] = state["mode"].clone()
    }
    if let Some((host, manager)) = text(&state["manager_run"]).split_once(":bot:") {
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
        let stages: Value = serde_json::from_slice(&bytes)?;
        if let Some(last) = stages.as_array().and_then(|a| a.last()) {
            s["stage"] = match text(&last["name"]) {
                "deliver" => "ship",
                "review" | "support_review" => "diff-review",
                "plan_review" => "plan-review",
                "harvest" => "finalize",
                stage => stage,
            }
            .into();
            s["rounds"] = last["round"].clone();
            s["stepStartedAt"] = last["last_transition_at"].clone()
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
            saved["startedAt"] = json!(millis(&f.started.into()).map(|n| n / 1000))
        }
        if !f.last.is_empty() {
            saved["at"] = json!(millis(&f.last.into()))
        }
        for k in ["turn", "model", "todoDone", "todoTotal", "startedAt"] {
            s[k] = saved[k].clone()
        }
        if s["turn"] == "open" && saved["at"].as_i64().is_some_and(|t| now() - t > 300000) {
            s["turn"] = "quiet".into()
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
