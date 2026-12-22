use super::Options;
use crate::workspace;
use serde_json::Value;
use slop_core::api::config::Config;
use slop_spine::{
    profile::{Choice, Resolved},
    ship::{child, output},
};
use std::{
    fs,
    io::{BufRead, IsTerminal, Read},
    path::{Path, PathBuf},
};
pub(super) fn source(
    o: &Options,
    repo: Option<&Path>,
    vault: Option<&Path>,
    input: Option<&str>,
) -> Result<String, String> {
    if o.has("resume") {
        let mode = crate::meter::mode(&o.name).ok_or("missing saved worker mode")?;
        return Ok(format!(
            "Mode: {mode}\n\nResume the interrupted session from {}-NOTES.md.",
            o.name
        ));
    }
    let mut text = if let Some(id) = o.get("issue") {
        output(
            child(repo.ok_or("issue requires a repository")?, "gh")?
                .args(["issue", "view", id, "--json", "body", "-q", ".body"]),
        )?
    } else if let Some(name) = o.get("note") {
        let root = vault.ok_or("missing vault")?;
        let path = root.join(name).canonicalize().map_err(|_| "missing note")?;
        if !path.starts_with(root)
            || !path.is_file()
            || path.metadata().map_err(|_| "missing note")?.len() > 1024 * 1024
        {
            return Err("invalid vault note".into());
        }
        fs::read_to_string(path).map_err(|_| "cannot read note")?
    } else if let Some(text) = input {
        text.into()
    } else {
        stdin()?
    };
    text.truncate(text.trim_end_matches('\n').len());
    if text.trim().is_empty() || text.len() > 1024 * 1024 - 128 || text.contains('\0') {
        return Err("empty or invalid kickoff".into());
    }
    Ok(if o.tool() == "codex" {
        format!("{}\n\n{text}", o.name)
    } else {
        text
    })
}

pub(crate) fn sessions(home: &Path) -> Result<PathBuf, String> {
    let env = std::env::var("SLOP_SESSION_ROOT")
        .or_else(|_| std::env::var("PLOT_SESSION_ROOT"))
        .ok();
    let config = Config::load(
        &workspace::home()?,
        env.iter().map(|s| ("SLOP_SESSION_ROOT", s.as_str())),
    )
    .map_err(|_| "invalid configuration")?;
    let root = PathBuf::from(
        config
            .get("paths.sessions")
            .and_then(|v| v.as_str())
            .ok_or("missing sessions root")?,
    );
    if root == home
        || root
            .ancestors()
            .any(|d| d.is_symlink() || d.join(".git").exists())
    {
        return Err("unsafe sessions root".into());
    }
    Ok(root)
}

fn stdin() -> Result<String, String> {
    if std::io::stdin().is_terminal() {
        return Err("pipe a kickoff on stdin".into());
    }
    let mut text = String::new();
    std::io::stdin()
        .take(1024 * 1024 + 1)
        .read_to_string(&mut text)
        .map_err(|_| "invalid kickoff")?;
    Ok(text)
}

/// Report text on stdin without waiting for it. An open pipe that stays silent counts as empty.
fn has_text() -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut stdin = std::io::stdin().lock();
    if stdin.is_terminal() {
        return false;
    }
    let mut seen = 0;
    while seen <= 1024 * 1024 {
        let now = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let ready = poll(&mut [PollFd::new(&stdin, PollFlags::IN)], Some(&now));
        if !ready.is_ok_and(|n| n > 0) {
            return false;
        }
        let read = match stdin.fill_buf() {
            Ok(bytes) if bytes.iter().any(|b| !b.is_ascii_whitespace()) => return true,
            Ok(bytes) if !bytes.is_empty() => bytes.len(),
            _ => return false,
        };
        stdin.consume(read);
        seen += read;
    }
    true
}

impl Options {
    /// `--issue` and `--note` fetch the kickoff, so text from the caller would be lost.
    pub(super) fn refuse_text(&self, input: Option<&str>) -> Result<(), String> {
        let hint = if let Some(id) = self.get("issue") {
            format!("--issue would drop the text on stdin. Use --issue-id {id} to start with it")
        } else if self.has("note") {
            "--note would drop the text on stdin. Leave --note out, and add --issue-id <n> if the text belongs to an issue"
                .into()
        } else {
            return Ok(());
        };
        if ["reload", "confirm", "abandon"].iter().any(|k| self.has(k))
            || !input.map_or_else(has_text, |text| !text.trim().is_empty())
        {
            return Ok(());
        }
        Err(hint)
    }

    pub(crate) fn remote_input(&self) -> Result<String, String> {
        self.refuse_text(None)?;
        if [
            "preflight",
            "reload",
            "confirm",
            "issue",
            "note",
            "abandon",
            "resume",
        ]
        .iter()
        .any(|k| self.has(k))
        {
            return Ok(String::new());
        }
        let text = stdin()?;
        if text.trim().is_empty() {
            return Err("empty kickoff".into());
        }
        Ok(text)
    }

    pub(super) fn native_effort(&self) -> Result<Option<(usize, String)>, String> {
        let mut effort = None;
        let mut native = self.native.iter().enumerate();
        while let Some((index, arg)) = native.next() {
            let value = match (self.tool(), arg.as_str()) {
                ("codex", "--no-alt-screen" | "--search")
                | ("claude", "--verbose" | "--debug" | "--chrome" | "--no-chrome") => continue,
                ("codex", "-c" | "--config") => {
                    let (_, setting) = native.next().ok_or("missing client setting")?;
                    if matches!(
                        setting.as_str(),
                        "approvals_reviewer=\"user\"" | "approvals_reviewer='user'"
                    ) {
                        continue;
                    }
                    let value = setting
                        .strip_prefix("model_reasoning_effort=")
                        .ok_or("unsupported client option or override")?;
                    value
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                        .unwrap_or(value)
                }
                ("claude", "--effort") => native.next().ok_or("missing client effort")?.1.as_str(),
                _ => return Err("unsupported client option or override".into()),
            };
            let valid = matches!(value, "low" | "medium" | "high")
                || matches!((self.tool(), value), ("codex", "xhigh") | ("claude", "max"));
            if !valid || effort.is_some() || self.has("tier") || self.has("kind") {
                return Err("invalid or duplicate client effort".into());
            }
            effort = Some((index, value.to_string()));
        }
        Ok(effort)
    }
}

pub(crate) fn saved_worker(
    o: &Options,
    saved: &Resolved,
    worker: &Value,
) -> Result<Choice, String> {
    saved_worker_for(o.tool(), saved, worker)
}

fn saved_worker_for(tool: &str, saved: &Resolved, worker: &Value) -> Result<Choice, String> {
    let choice: Choice =
        serde_json::from_value(worker.clone()).map_err(|_| "invalid saved worker")?;
    if choice.tool != tool
        || !super::models::printable(&choice.model)
        || !super::models::printable(&choice.effort)
        || !saved
            .tier
            .get(&choice.tier)
            .is_some_and(|t| t.contains_key(tool))
    {
        return Err("invalid saved worker".into());
    }
    Ok(choice)
}

pub(super) fn settings(
    o: &mut Options,
    ws: &Path,
    prior: Option<&Value>,
    light_allowed: bool,
    overrides: Option<super::models::Overrides>,
) -> Result<(Resolved, bool, Option<super::recovery::Repin>), String> {
    let effort = o.native_effort()?.map(|(i, value)| {
        o.native.drain(i..i + 2);
        value
    });
    let pinned = prior.filter(|row| row.get("release").is_some());
    let keep_pin = pinned.is_some() && !o.has("repin");
    let old_snapshot = if let Some(row) = pinned.filter(|_| o.has("repin")) {
        let text = fs::read_to_string(workspace::location(ws)?.join("spine.lock.toml"))
            .map_err(|_| "missing pinned profile")?;
        let mut saved: Resolved = toml::from_str(&text).map_err(|_| "invalid pinned profile")?;
        if let Some(worker) = row.get("worker") {
            let old_tool = row["tool"]
                .as_str()
                .or_else(|| saved.roles.get("worker").map(|r| r.tool.as_str()))
                .ok_or("invalid saved worker")?;
            let choice = saved_worker_for(old_tool, &saved, worker)?;
            saved.roles.insert("worker".into(), choice);
        }
        let digest = row["spine_digest"].as_str().unwrap_or("");
        Some(super::recovery::snapshot(&saved, digest))
    } else {
        None
    };
    let mut resolved = if let Some(row) = pinned.filter(|_| keep_pin) {
        if ["profile", "set", "kind"].iter().any(|k| o.has(k))
            || (o.has("tier") && !o.has("redispatch"))
        {
            return Err("cannot change the pinned spine profile".into());
        }
        let text = fs::read_to_string(workspace::location(ws)?.join("spine.lock.toml"))
            .map_err(|_| "missing pinned profile")?;
        let mut saved: Resolved = toml::from_str(&text).map_err(|_| "invalid pinned profile")?;
        if let Some(worker) = row.get("worker") {
            let choice = saved_worker(o, &saved, worker)?;
            saved.roles.insert("worker".into(), choice);
        }
        if saved.plot != o.plot
            || saved.roles.get("worker").is_none_or(|r| {
                r.tool != o.tool()
                    || o.get("model").is_some_and(|m| m != r.model)
                    || effort.as_ref().is_some_and(|e| *e != r.effort)
            })
        {
            return Err("pinned worker mismatch".into());
        }
        saved
    } else {
        o.profile(light_allowed)?
    };
    let record = if let Some(models) = overrides
        && o.tool() != "opencode"
    {
        models.select(o, &mut resolved, keep_pin)?
    } else {
        false
    };
    if let Some(value) = effort {
        resolved
            .roles
            .get_mut("worker")
            .ok_or("missing worker")?
            .effort = value;
    }
    let repin = if let Some(old) = old_snapshot {
        let digest = slop_spine::lock::digest_of(&resolved)?;
        let new = super::recovery::snapshot(&resolved, &digest);
        Some(super::recovery::Repin {
            changed: old != new,
            old,
            new,
        })
    } else {
        None
    };
    Ok((resolved, record, repin))
}

pub(super) fn mode(o: &Options, prior: Option<&Value>) -> Result<bool, String> {
    if let Some(saved) = prior {
        let unattended = saved["unattended"]
            .as_bool()
            .ok_or("missing pinned permission mode")?;
        if o.has("repin") && saved["tool"].as_str() != Some(o.tool()) {
            let full = slop_spine::resolve::full_permission(o.tool(), &o.plot)?;
            if full != unattended {
                return Err("saved permission mode disagrees with new tool".into());
            }
        }
        return Ok(unattended);
    }
    let full = slop_spine::resolve::full_permission(o.tool(), &o.plot)?;
    if !full && o.tool() == "agy" {
        return Err("agy worker cannot honor ask-first".into());
    }
    Ok(full)
}
