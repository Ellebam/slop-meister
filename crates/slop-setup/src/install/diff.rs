use serde_json::{Map, Value};
use slop_policy::api::{Client, render};
use std::{collections::BTreeSet, sync::LazyLock};

const LIMIT: usize = 512;
const HIDDEN: &str = "[redacted]";

// Both sides can contain local edits. Only display exact rules known to the
// binary, never infer safety from the command prefix or the absence of a match.
static PUBLIC_RULES: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    let mut rules = [
        "Read",
        "Write",
        "Edit",
        "Glob",
        "Grep",
        "Bash",
        "Bash(git push *)",
        "Bash(git status)",
    ]
    .map(String::from)
    .into_iter()
    .collect::<BTreeSet<_>>();
    for client in [Client::Claude, Client::Agy] {
        if let Ok(bytes) = render(client, slop_policy::rules::SOURCE)
            && let Ok(settings) = serde_json::from_slice::<Value>(&bytes)
        {
            for list in ["allow", "deny", "ask"] {
                for rule in settings["permissions"][list]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    if rule.len() <= 160
                        && !rule.contains(['/', '\\'])
                        && !rule.contains(char::is_control)
                    {
                        rules.insert(rule.into());
                    }
                }
            }
        }
    }
    rules
});

fn safe_value(path: &str, value: &Value, trusted_digest: bool) -> String {
    match (path, value) {
        ("release" | "manifest", Value::String(s))
            if trusted_digest && slop_core::hex::is_lower_hex(s, 64) =>
        {
            s.clone()
        }
        ("tool", Value::String(s))
            if matches!(s.as_str(), "claude" | "codex" | "agy" | "opencode") =>
        {
            s.clone()
        }
        (
            "autoMemoryEnabled" | "enableTerminalSandbox" | "useG1Credits" | "showFeedbackSurvey",
            Value::Bool(v),
        ) => v.to_string(),
        ("autoCompactWindow", Value::Number(n)) if n.is_u64() => n.to_string(),
        _ => HIDDEN.into(),
    }
}

fn rules(list: Option<&Value>) -> Option<BTreeSet<&str>> {
    match list {
        None => Some(BTreeSet::new()),
        Some(value) => value.as_array()?.iter().map(Value::as_str).collect(),
    }
}

fn fields(
    old: &Map<String, Value>,
    new: &Map<String, Value>,
    parent: &str,
    manifest: bool,
    managed: bool,
    emit: &mut impl FnMut(String) -> bool,
) {
    for key in old
        .keys()
        .chain(new.keys().filter(|k| !old.contains_key(*k)))
    {
        let (a, b) = (old.get(key), new.get(key));
        if a == b {
            continue;
        }
        let path = match (manifest, parent, key.as_str()) {
            (true, "", "release" | "manifest" | "actions" | "name" | "id" | "host" | "tool")
            | (
                false,
                "",
                "permissions"
                | "hooks"
                | "autoMode"
                | "autoMemoryEnabled"
                | "autoCompactWindow"
                | "attribution"
                | "enableTerminalSandbox"
                | "useG1Credits"
                | "showFeedbackSurvey"
                | "toolPermission"
                | "env",
            ) => key.clone(),
            (
                false,
                "permissions",
                "allow" | "deny" | "ask" | "additionalDirectories" | "defaultMode",
            )
            | (false, "autoMode", "allow" | "soft_deny") => format!("{parent}.{key}"),
            _ => HIDDEN.into(),
        };
        if matches!(path.as_str(), "permissions" | "autoMode")
            && a.is_none_or(Value::is_object)
            && b.is_none_or(Value::is_object)
        {
            let empty = Map::new();
            let left = a.and_then(Value::as_object).unwrap_or(&empty);
            let right = b.and_then(Value::as_object).unwrap_or(&empty);
            if !left.is_empty() || !right.is_empty() {
                fields(left, right, &path, manifest, managed, emit);
                continue;
            }
        }
        if matches!(
            path.as_str(),
            "permissions.allow" | "permissions.deny" | "permissions.ask"
        ) && let (Some(left), Some(right)) = (rules(a), rules(b))
            && left != right
        {
            for (verb, changes) in [
                ("removed", left.difference(&right)),
                ("added", right.difference(&left)),
            ] {
                for &rule in changes {
                    let value = if PUBLIC_RULES.contains(rule) {
                        rule
                    } else {
                        HIDDEN
                    };
                    if !emit(format!("{verb} {path}: {value}")) {
                        return;
                    }
                }
            }
            continue;
        }
        let line = match (a, b) {
            (Some(from), Some(to)) => format!(
                "modified {path}: {} -> {}",
                safe_value(&path, from, managed),
                safe_value(&path, to, manifest)
            ),
            (Some(from), None) => format!("removed {path}: {}", safe_value(&path, from, managed)),
            (None, Some(to)) => format!("added {path}: {}", safe_value(&path, to, manifest)),
            _ => unreachable!(),
        };
        if !emit(line) {
            return;
        }
    }
}

pub(super) fn summary(
    manifest: bool,
    managed: bool,
    old: &[u8],
    new: &[u8],
    lines: &mut Vec<String>,
    count: &mut usize,
) {
    let mut emit = |line: String| {
        if *count == LIMIT {
            lines.push("  summary truncated".into());
            *count += 1;
        }
        if *count > LIMIT {
            return false;
        }
        *count += 1;
        lines.push(format!("  {line}"));
        true
    };
    match (serde_json::from_slice(old), serde_json::from_slice(new)) {
        (Ok(Value::Object(a)), Ok(Value::Object(b))) => {
            fields(&a, &b, "", manifest, managed, &mut emit)
        }
        _ => {
            emit("JSON summary unavailable".into());
        }
    }
}
