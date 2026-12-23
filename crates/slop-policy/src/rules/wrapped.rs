use super::{Action, SOURCE, parse};
use crate::api::Decision;
use rustix::fs::OFlags;
use serde::Deserialize;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

#[derive(Deserialize)]
struct Settings {
    permissions: Permissions,
}

#[derive(Deserialize)]
struct Permissions {
    deny: Vec<String>,
}

fn read(path: &Path, forbidden: u32) -> Option<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(path)
        .ok()?;
    slop_core::api::paths::check_file(&file, path, forbidden).ok()?;
    let limit = 1024 * 1024;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > limit as usize {
        return None;
    }
    Some(bytes)
}

fn deny(bytes: &[u8]) -> Option<Vec<String>> {
    Some(
        serde_json::from_slice::<Settings>(bytes)
            .ok()?
            .permissions
            .deny,
    )
}

pub(crate) fn settings(path: &Path, forbidden: u32) -> Option<Vec<String>> {
    deny(&read(path, forbidden)?)
}

pub(crate) fn pattern<'a>(
    rule: &str,
    mut lines: impl Iterator<Item = &'a str>,
) -> Option<Option<usize>> {
    if rule.contains('*') {
        let expr = rule
            .split('*')
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(".*");
        let matcher = regex::Regex::new(&format!("(?s)^{expr}$")).ok()?;
        return Some(lines.position(|line| matcher.is_match(line)));
    }
    Some(lines.position(|line| {
        line == rule
            || line
                .strip_prefix(rule)
                .is_some_and(|tail| tail.starts_with(' '))
    }))
}

fn disclosure(args: &[&str]) -> bool {
    if args[0] != "op" {
        return false;
    }
    let words = args[1..]
        .iter()
        .copied()
        .filter(|w| !w.starts_with('-'))
        .collect::<Vec<_>>();
    words.iter().any(|w| matches!(*w, "read" | "inject"))
        || (words.iter().any(|w| matches!(*w, "item" | "items"))
            && (words.contains(&"get") || words.contains(&"share")))
        || (words.iter().any(|w| matches!(*w, "document" | "documents")) && words.contains(&"get"))
        || args.iter().any(|w| w.starts_with("--no-masking"))
}

pub(crate) fn wrapped(args: &[&str], workspace: Option<(&Path, &str)>) -> Option<Decision> {
    let mut args = args.to_vec();
    let name = Path::new(*args.first()?).file_name()?.to_str()?;
    if name.is_empty() || args.iter().any(|w| w.contains('\0')) {
        return None;
    }
    let original = args.join(" ");
    args[0] = name;
    if disclosure(&args) || crate::hooks::has_global_defaults_argv(&args)? {
        return Some(Decision::Deny);
    }
    let command = args.join(" ");
    if let Some((root, delivered)) = workspace {
        if !root.is_absolute() || root.join(".claude").symlink_metadata().ok()?.is_symlink() {
            return None;
        }
        let list = read(&root.join(".claude/access-settings.json"), 0o022)?;
        if slop_core::api::hex::sha256(&list) != delivered {
            return None;
        }
        for rule in deny(&list)? {
            if let Some(body) = rule.strip_prefix("Bash(") {
                let body = body.strip_suffix(')')?;
                let prefix = body.strip_suffix(" *").unwrap_or(body);
                if pattern(prefix, [command.as_str(), original.as_str()].into_iter())?.is_some() {
                    return Some(Decision::Deny);
                }
            } else if rule == "Bash" {
                return Some(Decision::Deny);
            }
        }
    }
    let policy = parse(SOURCE).ok()?;
    let mut decision = Decision::Allow;
    for (p, r) in policy.entries() {
        for line in [&original, &command] {
            let Some(tail) = line.strip_prefix(p) else {
                continue;
            };
            if !tail.is_empty() && !tail.starts_with(' ') {
                continue;
            }
            if r.decision == Action::Deny
                || r.deny_tokens
                    .iter()
                    .flatten()
                    .any(|t| tail.to_ascii_lowercase().contains(&t.to_ascii_lowercase()))
            {
                return Some(Decision::Deny);
            }
            if r.decision == Action::NeedsIntent {
                decision = Decision::Ask;
            }
        }
    }
    Some(decision)
}
