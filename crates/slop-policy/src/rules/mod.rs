mod wrapped;
use serde::Deserialize;
use slop_core::api::{Unavailable, names};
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

fn bot_guard(prefix: &str) -> bool {
    matches!(prefix, "* bot item set --ask*" | "* bot item set * --ask*")
}

impl Policy {
    // These are complete globs, not command prefixes for the general clients.
    pub fn bot_guards(&self) -> impl Iterator<Item = &str> {
        self.command
            .iter()
            .flat_map(Rule::prefixes)
            .filter(|p| bot_guard(p))
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &Rule)> {
        self.command
            .iter()
            .flat_map(|rule| rule.prefixes().map(move |p| (p, rule)))
            .filter(|(p, _)| !bot_guard(p))
    }
}

pub const SOURCE: &str = include_str!("../../../../assets/permissions.toml");

pub fn parse(source: &str) -> Result<Policy, Unavailable> {
    let mut policy: Policy = toml::from_str(source).map_err(|_| Unavailable)?;
    let prefix = regex::Regex::new(r"^[A-Za-z0-9_./-]+(?: [A-Za-z0-9_.:-]+)*$").unwrap();
    let token = regex::Regex::new(r"^[A-Za-z0-9_.%-]+$").unwrap();
    let memory = regex::Regex::new(r"^~(?:/[A-Za-z0-9_.*-]+)+$").unwrap();
    let mut seen = HashSet::new();
    for rule in policy.command.iter().chain([&policy.self_release]) {
        if rule.prefix.is_some() == rule.prefixes.is_some()
            || rule.prefixes().next().is_none()
            || rule.why.trim().is_empty()
            || (rule.allow_unless.is_some() && rule.ask_when.is_some())
            || rule.deny_tokens.is_some() && rule.decision == Action::Deny
        {
            return Err(Unavailable);
        }
        for p in rule.prefixes() {
            let valid = if bot_guard(p) {
                rule.decision == Action::Deny && !rule.remote_write && !rule.terminal_input
            } else {
                prefix.is_match(p)
            };
            // A rule holds for both names of this program, so a second one for the other name is a duplicate.
            if !valid || names::both(p).into_iter().any(|p| !seen.insert(p)) {
                return Err(Unavailable);
            }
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
        || policy.self_release.prefixes().any(bot_guard)
        || policy
            .exact
            .iter()
            .any(|p| bot_guard(p) || !seen.contains(p))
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
    let twins = |list: &[String]| list.iter().flat_map(|p| names::both(p)).collect();
    for rule in &mut policy.command {
        let list: Vec<String> = rule.prefixes().map(str::to_owned).collect();
        (rule.prefix, rule.prefixes) = (None, Some(twins(&list)));
    }
    policy.exact = twins(&policy.exact);
    Ok(policy)
}

#[cfg(test)]
mod tests {
    use crate::api::Decision;
    use std::os::unix::fs::PermissionsExt;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn only_explicit_denies_can_use_bot_globs() {
        use super::{SOURCE, parse};

        let guard = "* bot item set --ask*";
        let prefix = format!("prefix = '{guard}'");
        let valid =
            format!("{SOURCE}\n[[command]]\n{prefix}\ndecision = 'deny'\nwhy = 'Use the board'\n");
        let policy = parse(&valid).unwrap();
        assert!(policy.bot_guards().eq([guard]));
        assert!(
            policy
                .entries()
                .map(|(p, _)| p)
                .eq(parse(SOURCE).unwrap().entries().map(|(p, _)| p))
        );

        for bad in [
            "*",
            "* bot item set *",
            "* bot item * --ask*",
            "* bot item set --*",
            "* bot item set --ask* *",
            "gh *",
            "gh issue*",
        ] {
            assert!(parse(&valid.replace(guard, bad)).is_err(), "{bad}");
        }
        let release = SOURCE
            .lines()
            .find(|line| line.starts_with("self_release ="))
            .unwrap();
        let invalid_release =
            format!("self_release = {{ {prefix}, decision = 'deny', why = 'Use the board' }}");
        for invalid in [
            valid.replace("'deny'", "'allow'"),
            valid.replace("'deny'", "'needs_intent'"),
            format!("{valid}terminal_input = true"),
            format!("{valid}remote_write = true"),
            valid.replace(&prefix, &format!("prefixes = ['{guard}', '{guard}']")),
            valid.replace("exact = [", &format!("exact = ['{guard}', ")),
            SOURCE.replace(release, &invalid_release),
        ] {
            assert!(parse(&invalid).is_err());
        }
    }

    #[test]
    fn pinned_policy_must_be_readable_and_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        let path = workspace.join(".claude/access-settings.json");
        fs::create_dir(path.parent().unwrap()).unwrap();
        let pinned = |args: &[&str], digest: &str| {
            super::wrapped(args, Some((workspace, digest))).unwrap_or(Decision::Deny)
        };
        let digest = || slop_core::api::hex::sha256(fs::read(&path).unwrap_or_default());
        let decide = |args: &[&str]| pinned(args, &digest());
        assert_eq!(decide(&["example", "write"]), Decision::Deny);
        fs::write(
            &path,
            r#"{"permissions":{"deny":["Bash(example write *)"]}}"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(decide(&["example", "read"]), Decision::Allow);
        assert_eq!(decide(&["example", "write", "entry"]), Decision::Deny);
        let delivered = digest();
        assert_eq!(pinned(&["example", "read"], ""), Decision::Deny);
        fs::write(&path, r#"{"permissions":{"deny":[]}}"#).unwrap();
        assert_eq!(pinned(&["example", "read"], &delivered), Decision::Deny);
        fs::write(&path, r#"{"permissions":{"deny":false}}"#).unwrap();
        assert_eq!(decide(&["example", "read"]), Decision::Deny);
        fs::rename(&path, workspace.join("other")).unwrap();
        symlink(workspace.join("other"), &path).unwrap();
        assert_eq!(decide(&["example", "read"]), Decision::Deny);
    }
}
