use slop_core::Command;

// Buffer the response so a failed process cannot leave a partial decision on stdout.
pub const CODEX_GUARD: &str = r#"reply=$("$HOME/.local/bin/slop" hook guard 2>/dev/null) || exit 2
[ -z "$reply" ] || printf '%s\n' "$reply""#;
pub const AGY_GUARD: &str = r#"reply=$("$HOME/.local/bin/slop" hook agy-guard 2>/dev/null) && [ -n "$reply" ] || reply='{"decision":"deny","reason":"The Slopmeister guard failed, the command is refused."}'
printf '%s\n' "$reply""#;

pub fn codex_hash(mut group: serde_json::Value, event: &str) -> String {
    group["event_name"] = json!(event);
    group["hooks"][0]["async"] = json!(false);
    format!("sha256:{}", slop_core::api::hex::sha256(group.to_string()))
}

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["hook", "guard"],
        flags: &[],
    },
    Command {
        path: &["hook", "agy-guard"],
        flags: &[],
    },
    Command {
        path: &["hook", "notice"],
        flags: &[],
    },
    Command {
        path: &["hook", "state"],
        flags: &[],
    },
];

#[cfg(test)]
mod tests;

mod agy;
pub use agy::{SETTINGS as AGY_SETTINGS, home_denies as agy_home_denies, unusable as agy_unusable};
mod memory;
mod shell;
mod state;

use crate::rules::{self, Policy};
use serde_json::{Value, json};
use std::path::Path;

const MEMORY: &str = "Slopmeister refuses writes into a client's private memory folder. The vault is the only memory, see the global instructions.";
const RESTRICTED: &str = "Slopmeister refuses GitLab API credential endpoints. Use op for secrets, see the global instructions.";
pub(super) const DEFAULTS_GLOBAL: &str = "Slopmeister refuses host-side defaults write or delete targeting macOS global preferences. Use xcrun simctl spawn <udid> defaults write -g for simulator locale changes.";

pub(super) fn defaults_global_target(cmd: &str) -> bool {
    let mut words = cmd.split_whitespace();
    let Some(program) = words.next() else {
        return false;
    };
    if Path::new(program).file_name().and_then(|s| s.to_str()) != Some("defaults") {
        return false;
    }
    let mut word = words.next();
    while let Some(opt) = word {
        if opt == "-currentHost" {
            word = words.next();
        } else if opt == "-host" {
            let _host = words.next();
            word = words.next();
        } else {
            break;
        }
    }
    if !matches!(word, Some("write" | "delete")) {
        return false;
    }
    let Some(domain) = words.next() else {
        return false;
    };
    let is_global_path = |arg: &str| {
        let lower = arg.to_ascii_lowercase();
        let stripped = lower.strip_suffix(".plist").unwrap_or(&lower);
        stripped.ends_with(".globalpreferences")
    };
    let lower = domain.to_ascii_lowercase();
    domain == "-g"
        || matches!(lower.as_str(), "-globaldomain" | "nsglobaldomain")
        || is_global_path(domain)
        || words.any(is_global_path)
}

pub(crate) fn has_global_defaults_argv(args: &[&str]) -> Option<bool> {
    let mut words = args;
    while let Some((head, tail)) = words.split_first() {
        if *head != "env"
            && !head.split_once('=').is_some_and(|(key, _)| {
                !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        {
            break;
        }
        words = tail;
    }
    if !words.is_empty() && defaults_global_target(&words.join(" ")) {
        return Some(true);
    }
    if let Some(i) = words.iter().position(|word| {
        matches!(
            word.rsplit('/').next(),
            Some("sh" | "bash" | "zsh" | "dash")
        )
    }) {
        let tail = &words[i + 1..];
        if tail.iter().any(|w| {
            w.strip_prefix('-')
                .is_some_and(|s| s.contains('c') && s.bytes().all(|b| b.is_ascii_alphabetic()))
        }) {
            for arg in tail {
                if shell::commands(arg)?
                    .iter()
                    .any(|cmd| defaults_global_target(cmd))
                {
                    return Some(true);
                }
            }
        }
    }
    Some(false)
}

// Codex execpolicy enforces forbidden and prompt rules from its rules files. This hook adds only what execpolicy cannot
// express, which is global defaults writes, including forms no prefix rule can match, deny_tokens after a prefix and
// patches into private memory. Other commands pass.
fn codex(
    event: &Value,
    home: &Path,
    policy: &Policy,
    folders: &[String],
) -> Option<Option<&'static str>> {
    let Some(tool) = event.get("tool_name").and_then(Value::as_str) else {
        return Some((!event.is_object()).then_some(MEMORY));
    };
    if !matches!(tool, "Bash" | "apply_patch") {
        return Some(None);
    }
    let Some(text) = event["tool_input"]["command"].as_str() else {
        return Some(Some(MEMORY));
    };
    if tool == "Bash" {
        for cmd in shell::commands(text)? {
            if defaults_global_target(&cmd) {
                return Some(Some(DEFAULTS_GLOBAL));
            }
            for (p, r) in policy
                .entries()
                .filter(|(p, r)| r.deny_tokens.is_some() && !p.starts_with("defaults "))
            {
                if let Some(rest) = cmd.strip_prefix(p).and_then(|s| s.strip_prefix(' ')) {
                    let rest = rest.to_ascii_lowercase();
                    if r.deny_tokens
                        .iter()
                        .flatten()
                        .any(|s| rest.contains(&s.to_ascii_lowercase()))
                    {
                        return Some(Some(RESTRICTED));
                    }
                }
            }
        }
        if !text.contains("apply_patch") && !text.contains("applypatch") {
            return Some(None);
        }
    }
    let cwd = Path::new(event["cwd"].as_str().unwrap_or_default());
    let mut patterns = policy.private_memory.paths.clone();
    patterns.extend_from_slice(folders);
    Some(memory::denied(text, cwd, home, &patterns)?.then_some(MEMORY))
}

fn guard(
    agy: bool,
    event: &Value,
    home: &Path,
    session: Option<&str>,
    folders: &[String],
) -> (u8, Option<Value>) {
    let policy = home
        .is_absolute()
        .then(|| rules::parse(rules::SOURCE).ok())
        .flatten();
    if agy {
        let answer = policy
            .and_then(|p| agy::decision(event, home, session, &p))
            .unwrap_or_else(|| {
                json!({
                    "decision": "deny",
                    "reason": "The Slopmeister guard failed, the command is refused."
                })
            });
        return (0, Some(answer));
    }
    match policy.and_then(|p| codex(event, home, &p, folders)) {
        None => (2, None),
        Some(None) => (0, None),
        Some(Some(reason)) => (
            0,
            Some(
                json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":reason}}),
            ),
        ),
    }
}

fn read_event(input: impl std::io::Read) -> Value {
    use std::io::Read;
    const MAX_EVENT: u64 = 1024 * 1024;
    let mut bytes = Vec::new();
    input
        .take(MAX_EVENT + 1)
        .read_to_end(&mut bytes)
        .ok()
        .filter(|&n| n <= MAX_EVENT as usize)
        .and_then(|_| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_default()
}

pub(crate) fn run(name: &str, args: &[String]) -> (u8, Option<Value>) {
    use std::env;
    let home = env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let event = read_event(std::io::stdin().lock());
    match name {
        "state" => {
            state::handle(&home, event, args);
            (0, None)
        }
        "notice" => (0, crate::prompt::notice(&home, &event)),
        "guard" => guard(false, &event, &home, None, args),
        "agy-guard" => {
            let session = env::var_os("SLOPMEISTER_AGY_DENY");
            guard(
                true,
                &event,
                &home,
                session.as_ref().map(|s| s.to_str().unwrap_or_default()),
                args,
            )
        }
        _ => (78, None),
    }
}
