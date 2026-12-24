use super::{memory, shell};
use crate::render;
use crate::rules::{self, Policy};
use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;

fn bot(cwd: &Path, home: &Path) -> bool {
    if !cwd.is_absolute() || !cwd.is_dir() {
        return false;
    }
    let (Ok(dir), Ok(root)) = (cwd.canonicalize(), home.join(".orca/bots").canonicalize()) else {
        return false;
    };
    dir != root && dir.starts_with(root)
}

fn first_match(body: &str, commands: &[String]) -> Option<Option<usize>> {
    let Some(regex) = body.strip_prefix("regex:") else {
        return rules::pattern(body, commands.iter().map(String::as_str));
    };
    // Rust regex has no lookahead. The generated negative prefix excludes explicit reads.
    let (exclude, expr) = if let Some(rest) = regex.strip_prefix("^(?!(?:") {
        let (reads, suffix) = rest.split_once(")(?: |$))")?;
        (
            Some(Regex::new(&format!("^(?:{reads})(?: |$)")).ok()?),
            suffix,
        )
    } else {
        (None, regex)
    };
    let matcher = Regex::new(&format!("^(?:{expr})")).ok()?;
    Some(commands.iter().position(|cmd| {
        !exclude.as_ref().is_some_and(|r| r.is_match(cmd)) && matcher.is_match(cmd)
    }))
}

pub const SETTINGS: &str = ".gemini/antigravity-cli/settings.json";

/// Returns the first deny the guard cannot evaluate, which makes it refuse every command.
pub fn unusable(denies: &[String]) -> Option<usize> {
    // An empty command list reaches first_match's None only when the rule cannot be compiled.
    denies
        .iter()
        .position(|rule| {
            match rule
                .strip_prefix("command(")
                .and_then(|s| s.strip_suffix(')'))
            {
                Some(body) => first_match(body, &[]).is_none(),
                None => rule.starts_with("command"),
            }
        })
        .map(|index| index + 1)
}

fn settings(home: &Path) -> Result<Vec<String>, String> {
    rules::settings(&home.join(SETTINGS), slop_core::api::paths::OWN_GROUP).ok_or_else(|| {
        format!("~/{SETTINGS} is missing, not valid agy settings or writable by others, fix it or run ikarus install")
    })
}

fn invalid(rule: usize) -> String {
    format!("~/{SETTINGS} has invalid deny rule #{rule}, check its command syntax")
}

pub fn home_denies(home: &Path) -> Result<Vec<String>, String> {
    let denies = settings(home)?;
    if let Some(rule) = unusable(&denies) {
        return Err(invalid(rule));
    }
    Ok(denies)
}

pub(super) fn decision(
    event: &Value,
    home: &Path,
    session: Option<&str>,
    policy: &Policy,
) -> Option<Value> {
    let line = event["toolCall"]["args"]["CommandLine"].as_str()?;
    let cwd = Path::new(event["cwd"].as_str().unwrap_or_default());
    let deny = |reason: String| {
        Some(json!({
            "decision":"deny",
            "reason":format!("The Slopmeister guard refuses every command because {reason}.")
        }))
    };
    let home_rules = match settings(home) {
        Ok(rules) => rules,
        Err(reason) => return deny(reason),
    };
    let extra: Vec<String> = serde_json::from_str(session.unwrap_or("[]")).ok()?;
    let commands = shell::commands(line)?;
    if commands
        .iter()
        .any(|cmd| super::defaults_global_target(cmd))
    {
        return Some(json!({
            "decision": "deny",
            "reason": super::DEFAULTS_GLOBAL
        }));
    }
    let read = super::plain_read(line);
    if commands
        .iter()
        .any(|cmd| super::restricted(cmd, read.as_deref(), policy))
    {
        return Some(json!({"decision":"deny","reason":super::RESTRICTED}));
    }
    // The generated patterns cannot tell a path from a word. A plain read was judged above.
    let judged = read.map_or_else(Vec::new, |_| render::api_words(policy));
    let bot = bot(cwd, home);
    // Keep Python's command order, compiling each rule only once.
    let mut remaining = commands.as_slice();
    let mut refused = None;
    for (i, rule) in home_rules.iter().chain(&extra).enumerate() {
        let local = i < home_rules.len();
        let Some(body) = rule
            .strip_prefix("command(")
            .and_then(|s| s.strip_suffix(')'))
        else {
            if local && !rule.starts_with("command") {
                continue;
            }
            return if local { deny(invalid(i + 1)) } else { None };
        };
        if local && bot && policy.entries().any(|(p, r)| r.terminal_input && p == body) {
            continue;
        }
        if judged.iter().any(|s| s == body) {
            continue;
        }
        let Some(matched) = first_match(body, remaining) else {
            return if local { deny(invalid(i + 1)) } else { None };
        };
        if let Some(index) = matched {
            refused = Some(rule);
            remaining = &remaining[..index];
            if remaining.is_empty() {
                break;
            }
        }
    }
    if let Some(rule) = refused {
        return Some(json!({
            "decision": "deny",
            "reason": format!("Slopmeister's deny list refuses {rule}, see the global instructions.")
        }));
    }
    if (line.contains("apply_patch") || line.contains("applypatch"))
        && memory::denied(line, cwd, home, &policy.private_memory.paths)?
    {
        return Some(json!({"decision":"deny","reason":super::MEMORY}));
    }
    Some(json!({"decision":"allow"}))
}
