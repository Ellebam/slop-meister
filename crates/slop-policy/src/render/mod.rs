mod agy;
mod claude;

use crate::api::Client;
use serde::{Serialize, Serializer};
use slop_core::api::Unavailable;
use std::collections::HashMap;

use crate::rules::{Action, Policy};
use std::fmt::Write;

fn codex(policy: &Policy) -> Vec<u8> {
    let mut out = String::from("# Generated from assets/permissions.toml. Do not edit.\n");
    for (prefix, rule) in policy.entries() {
        let decision = match rule.decision {
            Action::Allow => "allow",
            Action::NeedsIntent => "prompt",
            Action::Deny => "forbidden",
        };
        let mut why = rule.why.clone();
        if rule.decision == Action::NeedsIntent && !policy.exact.iter().any(|s| s == prefix) {
            why.push(' ');
            why.push_str(&policy.order);
        }
        let words = prefix
            .split_whitespace()
            .map(|w| serde_json::to_string(w).unwrap())
            .collect::<Vec<_>>()
            .join(", ");
        let reason = serde_json::to_string(&why).unwrap();
        writeln!(
            out,
            r#"prefix_rule(pattern=[{words}], decision="{decision}", justification={reason})"#
        )
        .unwrap();
    }
    ascii_json(out)
}

// Python's json.dumps escapes each non-ASCII UTF-16 code unit, including surrogate pairs.
pub(crate) fn ascii_json(text: String) -> Vec<u8> {
    if text.bytes().all(|b| b < 0x7f) {
        return text.into_bytes();
    }
    let mut out = String::with_capacity(text.len());
    for unit in text.encode_utf16() {
        if unit < 0x7f {
            out.push(unit as u8 as char);
        } else {
            write!(out, r"\u{unit:04x}").unwrap();
        }
    }
    out.into_bytes()
}

fn json(value: impl Serialize) -> Result<Vec<u8>, Unavailable> {
    let mut text = serde_json::to_string_pretty(&value).map_err(|_| Unavailable)?;
    text.push('\n');
    Ok(ascii_json(text))
}

pub(crate) fn render(client: Client, policy: &Policy) -> Result<Vec<u8>, Unavailable> {
    match client {
        Client::Codex => Ok(codex(policy)),
        Client::OpenCode => json(opencode(policy)),
        Client::Agy => json(agy::settings(policy)),
        Client::Claude => json(claude::settings(policy)?),
    }
}

fn forms(prefix: &str) -> [String; 2] {
    [prefix.to_owned(), format!("{prefix} *")]
}

fn exceptions<'a>(
    prefix: &'a str,
    tokens: impl Iterator<Item = &'a String> + 'a,
) -> impl Iterator<Item = String> + 'a {
    tokens.flat_map(move |token| {
        if token.starts_with('-') {
            vec![format!("{prefix} {token}*"), format!("{prefix} * {token}*")]
        } else {
            vec![format!("{prefix} *{token}*")]
        }
    })
}

/// The patterns that search an API command for words, which the agy guard replaces for a plain read.
pub(crate) fn api_words(policy: &Policy) -> Vec<String> {
    let field = |t: &&String| matches!(t.as_str(), "-F" | "-iF" | "--field");
    policy
        .entries()
        .filter(|(p, _)| p.starts_with("gh api -") || p.starts_with("glab api"))
        .flat_map(|(p, r)| {
            let fields = [&r.ask_when, &r.refuse_without_review];
            let fields = fields.into_iter().flatten().flatten().filter(field);
            exceptions(p, fields.chain(r.deny_tokens.iter().flatten()))
        })
        .collect()
}

// OpenCode uses the last matching key. Replacing a value must not move its key.
#[derive(Default)]
struct Bash {
    keys: Vec<String>,
    values: HashMap<String, &'static str>,
}

impl Bash {
    fn add(&mut self, keys: impl IntoIterator<Item = String>, value: &'static str) {
        for key in keys {
            if self.values.insert(key.clone(), value).is_none() {
                self.keys.push(key);
            }
        }
    }
}

impl Serialize for Bash {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.keys.iter().map(|k| (k, self.values[k])))
    }
}

#[derive(Serialize)]
struct OpenCode {
    bash: Bash,
}

fn opencode(policy: &Policy) -> OpenCode {
    let mut bash = Bash::default();
    bash.add(["*".to_owned()], "allow");
    for (action, word) in [
        (Action::Allow, "allow"),
        (Action::NeedsIntent, "ask"),
        (Action::Deny, "deny"),
    ] {
        for (p, r) in policy.entries().filter(|(_, r)| r.decision == action) {
            bash.add(forms(p), word);
            let tokens = r.refuse_without_review.iter().flatten().chain(
                r.ask_when
                    .iter()
                    .filter(|_| p.starts_with("gh api "))
                    .flatten(),
            );
            bash.add(exceptions(p, tokens), "deny");
        }
        if action == Action::NeedsIntent {
            for s in &policy.service_action {
                bash.add(
                    forms(&format!("*/service-actions/{}/entry.py", s.action)),
                    "deny",
                );
            }
        }
    }
    for (p, r) in policy.entries() {
        bash.add(
            exceptions(p, r.deny_tokens.iter().chain(&r.allow_unless).flatten()),
            "deny",
        );
    }
    OpenCode { bash }
}

#[test]
fn json_uses_the_python_ascii_escapes_for_policy_text() {
    assert_eq!(
        json("café \u{7f} \u{1f4cb}").unwrap(),
        b"\"caf\\u00e9 \\u007f \\ud83d\\udccb\"\n"
    );
}
