mod wrapped;
use serde::Deserialize;
use slop_core::api::Unavailable;
use std::collections::HashSet;
pub(crate) use wrapped::{pattern, settings, wrapped};

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Allow,
    NeedsIntent,
    Deny,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(default)]
    pub remote_write: bool,
    #[serde(default)]
    pub terminal_input: bool,
    pub deny_tokens: Option<Vec<String>>,
    pub ask_when: Option<Vec<String>>,
    pub allow_unless: Option<Vec<String>>,
    pub refuse_without_review: Option<Vec<String>>,
    pub prefix: Option<String>,
    pub prefixes: Option<Vec<String>>,
    pub decision: Action,
    pub why: String,
}

impl Rule {
    pub fn prefixes(&self) -> impl Iterator<Item = &str> {
        self.prefix
            .iter()
            .chain(self.prefixes.iter().flatten())
            .map(String::as_str)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub action: String,
    pub decision: Action,
    pub why: String,
    pub credential_allow: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Read {
    pub decision: Action,
    pub why: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memory {
    pub paths: Vec<String>,
    pub why: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub board_action: String,
    pub private_memory: Memory,
    pub service_read: Read,
    pub ci_rerun: Read,
    #[serde(default)]
    pub service_action: Vec<Service>,
    pub order: String,
    pub exact: Vec<String>,
    pub command: Vec<Rule>,
    pub self_release: Rule,
}

impl Policy {
    pub fn entries(&self) -> impl Iterator<Item = (&str, &Rule)> {
        self.command
            .iter()
            .flat_map(|rule| rule.prefixes().map(move |p| (p, rule)))
    }
}

pub const SOURCE: &str = include_str!("../../../../src/permissions.toml");

pub fn parse(source: &str) -> Result<Policy, Unavailable> {
    let policy: Policy = toml::from_str(source).map_err(|_| Unavailable)?;
    let prefix = regex::Regex::new(r"^[A-Za-z0-9_./-]+(?: [A-Za-z0-9_.:-]+)*$").unwrap();
    let token = regex::Regex::new(r"^[A-Za-z0-9_.%-]+$").unwrap();
    let memory = regex::Regex::new(r"^~(?:/[A-Za-z0-9_.*-]+)+$").unwrap();
    let mut seen = HashSet::new();
    for rule in policy.command.iter().chain([&policy.self_release]) {
        if rule.prefix.is_some() == rule.prefixes.is_some()
            || rule.prefixes().next().is_none()
            || rule.why.trim().is_empty()
            || rule
                .prefixes()
                .any(|p| !prefix.is_match(p) || !seen.insert(p))
            || (rule.allow_unless.is_some() && rule.ask_when.is_some())
            || rule.deny_tokens.is_some() && rule.decision == Action::Deny
        {
            return Err(Unavailable);
        }
        let intent = [
            &rule.allow_unless,
            &rule.ask_when,
            &rule.refuse_without_review,
        ];
        if rule.decision != Action::NeedsIntent && intent.iter().any(|s| s.is_some()) {
            return Err(Unavailable);
        }
        for tokens in intent.into_iter().chain([&rule.deny_tokens]).flatten() {
            if tokens.is_empty() || tokens.iter().any(|s| !token.is_match(s)) {
                return Err(Unavailable);
            }
        }
    }
    let mut services = HashSet::new();
    for entry in &policy.service_action {
        if !matches!(entry.action.as_str(), "jira-write" | "confluence-write")
            || !services.insert(&entry.action)
            || entry.decision != Action::NeedsIntent
            || entry.why.trim().is_empty()
            || entry.credential_allow.trim().is_empty()
        {
            return Err(Unavailable);
        }
    }
    let folders = &policy.private_memory;
    if policy.order.trim().is_empty()
        || policy.board_action.trim().is_empty()
        || policy.command.is_empty()
        || policy.exact.iter().any(|p| !seen.contains(p.as_str()))
        || folders.why.trim().is_empty()
        || folders.paths.is_empty()
        || folders
            .paths
            .iter()
            .any(|p| !memory.is_match(p) || p.split('/').any(|s| matches!(s, "." | "..")))
        || [&policy.service_read, &policy.ci_rerun]
            .iter()
            .any(|r| r.decision != Action::Allow || r.why.trim().is_empty())
    {
        return Err(Unavailable);
    }
    Ok(policy)
}

#[cfg(test)]
mod tests {
    use crate::api::Decision;
    use std::os::unix::fs::PermissionsExt;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn pinned_policy_must_be_readable_and_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        let path = workspace.join(".claude/access-settings.json");
        fs::create_dir(path.parent().unwrap()).unwrap();
        let decide =
            |args: &[&str]| super::wrapped(args, Some(workspace)).unwrap_or(Decision::Deny);
        assert_eq!(decide(&["example", "write"]), Decision::Deny);
        fs::write(
            &path,
            r#"{"permissions":{"deny":["Bash(example write *)"]}}"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(decide(&["example", "read"]), Decision::Allow);
        assert_eq!(decide(&["example", "write", "entry"]), Decision::Deny);
        fs::write(&path, r#"{"permissions":{"deny":false}}"#).unwrap();
        assert_eq!(decide(&["example", "read"]), Decision::Deny);
        fs::rename(&path, workspace.join("other")).unwrap();
        symlink(workspace.join("other"), &path).unwrap();
        assert_eq!(decide(&["example", "read"]), Decision::Deny);
    }
}
