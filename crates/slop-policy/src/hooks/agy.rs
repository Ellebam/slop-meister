use super::{memory, shell};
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

pub(super) fn decision(
    event: &Value,
    home: &Path,
    session: Option<&str>,
    policy: &Policy,
) -> Option<Value> {
    let line = event["toolCall"]["args"]["CommandLine"].as_str()?;
    let cwd = Path::new(event["cwd"].as_str().unwrap_or_default());
    let home_rules = rules::settings(&home.join(".gemini/antigravity-cli/settings.json"))?;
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
            return None;
        };
        if local && bot && policy.entries().any(|(p, r)| r.terminal_input && p == body) {
            continue;
        }
        if let Some(index) = first_match(body, remaining)? {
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
