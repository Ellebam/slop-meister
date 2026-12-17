use super::{Action, Policy, exceptions};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Settings {
    permissions: Permissions,
    tool_permission: &'static str,
    enable_terminal_sandbox: bool,
    show_feedback_survey: bool,
    use_g1_credits: bool,
}

#[derive(Serialize)]
struct Permissions {
    allow: Vec<String>,
    deny: Vec<String>,
}

fn escape(text: &str) -> String {
    text.replace(' ', r"\ ")
        .replace('-', r"\-")
        .replace('.', r"\.")
}

pub(super) fn settings(policy: &Policy) -> Settings {
    let mut allow = vec!["command(*)".into(), "read_url(*)".into()];
    let mut deny = Vec::new();
    let reads = policy
        .entries()
        .filter(|(p, _)| p.starts_with("gh api ") && p.ends_with(" GET"))
        .map(|(p, _)| escape(p))
        .collect::<Vec<_>>()
        .join("|");
    for (p, r) in policy.entries() {
        let form = format!("command({p})");
        if r.decision == Action::Deny || r.terminal_input {
            deny.push(form);
            continue;
        }
        allow.push(form);
        let tokens = [
            &r.allow_unless,
            &r.ask_when,
            &r.refuse_without_review,
            &r.deny_tokens,
        ]
        .into_iter()
        .flatten()
        .flatten();
        if p == "gh api" && !reads.is_empty() {
            deny.extend(tokens.map(|token| {
                format!(
                    r"command(regex:^(?!(?:{reads})(?: |$)){} (?s:.* )?{})",
                    escape(p),
                    escape(token)
                )
            }));
        } else {
            deny.extend(exceptions(p, tokens).map(|s| format!("command({s})")));
        }
    }
    let release = if policy.self_release.decision == Action::Deny {
        &mut deny
    } else {
        &mut allow
    };
    for p in policy.self_release.prefixes() {
        release.push(format!(
            "command(regex:.*/bin/slopmeister {})",
            p.replace('.', r"\.")
        ));
    }
    for s in &policy.service_action {
        deny.push(format!(
            r"command(regex:.*/service-actions/{}/entry\.py)",
            s.action
        ));
    }
    deny.extend(policy.bot_guards().map(|p| format!("command({p})")));
    Settings {
        permissions: Permissions { allow, deny },
        tool_permission: "always-proceed",
        enable_terminal_sandbox: false,
        show_feedback_survey: false,
        use_g1_credits: false,
    }
}
