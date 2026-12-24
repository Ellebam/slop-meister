//! Both names of the program must meet the same rules in every client.
use super::{payload::Files, permissions};
use crate::clients::policy;
use regex::Regex;
use serde_json::{Value, json};
use slop_core::api::names;
use slop_policy::{
    api::{Client, Decision, render, wrapped_command},
    rules::{SOURCE, parse},
};
use std::{collections::HashSet, ffi::OsString, path::Path, sync::LazyLock};

/// Each rule as a line with its decision, so that a twin with another decision does not count.
fn lines(value: &Value, at: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                lines(value, &format!("{at} | {key}"), out)
            }
        }
        Value::Array(list) => list.iter().for_each(|value| lines(value, at, out)),
        value => out.push(format!("{at} | {value}")),
    }
}

fn exchange(rule: &str) -> String {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(^|[^\w.-])(slop|ikarus)([\\?]*[ \x22])").unwrap());
    WORD.replace_all(rule, |found: &regex::Captures| {
        let other = if &found[2] == names::NAMES[0] { 1 } else { 0 };
        format!("{}{}{}", &found[1], names::NAMES[other], &found[3])
    })
    .into_owned()
}

fn session(state: &Value) -> Vec<(&'static str, String)> {
    let mut state = state.clone();
    state["grants"] = json!([]);
    let state = &state;
    let (ws, home) = (Path::new("/work"), Path::new("/home/test"));
    let mut claude: Value =
        serde_json::from_slice(&render(Client::Claude, SOURCE).unwrap()).unwrap();
    let mut files = Files::new();
    let release = Path::new("/release/slop");
    let perms = &mut claude["permissions"];
    permissions::apply(&mut files, perms, ws, release, home, state, SOURCE).unwrap();
    let codex = files
        .into_values()
        .map(|(bytes, _)| String::from_utf8(bytes).unwrap());
    let (agy, denies) = policy::agy(SOURCE, home, ws, state).unwrap();
    vec![
        ("claude", claude["permissions"].to_string()),
        ("codex", codex.collect()),
        ("opencode", policy::opencode(SOURCE, home, state).unwrap()),
        ("agy", agy),
        ("agy guard", denies),
    ]
}

#[test]
fn every_rule_holds_for_both_names() {
    for (role, state) in [
        ("open", json!({"commit":"allow","shipping":"allow"})),
        ("closed", json!({"commit":"allow","shipping":"deny"})),
        ("no commits", json!({"commit":"deny","shipping":"allow"})),
        (
            "proof",
            json!({"commit":"allow","shipping":"allow","proof_owner":{"name":"owner"}}),
        ),
        (
            "full",
            json!({"commit":"deny","shipping":"deny","unattended":true}),
        ),
        (
            "dispatcher",
            json!({"commit":"allow","shipping":"deny","run":"dispatcher"}),
        ),
    ] {
        for (client, text) in session(&state) {
            let mut rules = Vec::new();
            match serde_json::from_str(&text) {
                Ok(value) => lines(&value, "", &mut rules),
                Err(_) => rules.extend(text.lines().map(str::to_owned)),
            }
            let known: HashSet<_> = rules.iter().collect();
            let (mut first, mut second) = (0, 0);
            for rule in &rules {
                let other = exchange(rule);
                assert!(known.contains(&other), "{role} {client} lacks {other}");
                if other != *rule {
                    let old = other.contains(names::NAMES[1]);
                    *(if old { &mut first } else { &mut second }) += 1;
                }
            }
            assert_eq!(first, second, "{role} {client}");
            println!(
                "{role}, {client}: {} rules, {first} for each name",
                rules.len()
            );
            // An open session needs no guard, and agy starts no proof session.
            if client != "agy guard" || !matches!(role, "open" | "proof") {
                assert!(first > 0, "{role} {client} has no rule for this program");
            }
        }
    }
}

#[test]
fn every_command_gets_the_same_answer_under_both_names() {
    let policy = parse(SOURCE).unwrap();
    let mut walked = 0;
    for (prefix, _) in policy
        .entries()
        .filter(|(prefix, _)| prefix.starts_with("slop "))
    {
        let answers = names::both(prefix).into_iter().map(|line| {
            let argv: Vec<OsString> = line.split(' ').map(OsString::from).collect();
            wrapped_command(&argv, None)
        });
        let answers: Vec<Decision> = answers.collect();
        assert!(answers[0] == answers[1], "{prefix}");
        walked += 1;
    }
    assert!(walked > 0);
}
