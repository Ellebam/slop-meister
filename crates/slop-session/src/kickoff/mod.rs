use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["kickoff", "check"],
        flags: &[],
    },
    Command {
        path: &["kickoff", "rules"],
        flags: &[],
    },
];

const RULES: &[(&str, &str, &str)] = &[
    (
        "read-first",
        "read .?agents\\.md.? (in full )?first",
        "the agreement loads automatically",
    ),
    (
        "notes-file",
        "create .?[A-Z0-9-]*NOTES\\.md|frozen heading",
        "the spine paragraph of the agreement",
    ),
    (
        "dummy-shape",
        "dummy shape|four-beat|one decision per message|operator silence approves nothing",
        "the one message of the agreement",
    ),
    (
        "review-halts",
        "launched once by the operator|never start (one|them|it) yourself|stop at each gate|both external review gates apply",
        "the review section of the agreement",
    ),
    (
        "close-out",
        "close[- ]out at every|run (the |a )?close-out|harvest at every|run (the |a )?harvest",
        "harvest, which the operator orders",
    ),
    (
        "spine-run",
        "run the (whole |entire )?((seven|ten)-step )?spine",
        "the mode line",
    ),
    (
        "writing-style",
        "em dash|semicolon|writing style",
        "the writing style rule of the agreement",
    ),
    (
        "field-facts",
        "field fact",
        "the security section of the agreement",
    ),
    (
        "dist-generated",
        "dist/. is generated|edit(ed)? .?dist/?. by hand",
        "the project rules of the slopmeister",
    ),
    (
        "task-check",
        "task check. before",
        "the project rules of the slopmeister",
    ),
    (
        "debug-first",
        "debug first|diagnose (first|before)",
        "the global layer",
    ),
    (
        "commit-messages",
        "co-authored|attribution (line|trailer)|imperative line",
        "the global layer",
    ),
];

use crate::api::ResultData;
use regex::RegexSetBuilder;
use std::io::{self, Read};

/// A kickoff text carries one well-formed Goal block.
pub(crate) fn has_goal(text: &str) -> bool {
    let text = text.replace('\r', "");
    let mut issues = Vec::new();
    goal(&text.split('\n').collect::<Vec<_>>(), &mut issues) && issues.is_empty()
}

/// Add the shape problems of the Goal block. True when the text has one `Goal:` line.
fn goal(lines: &[&str], issues: &mut Vec<String>) -> bool {
    let mut fenced = false;
    let mut goals = Vec::new();
    let mut done = None;
    let lines: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(i, &line)| {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                return "";
            }
            if fenced {
                return "";
            }
            if line.starts_with("Goal:") {
                goals.push(i);
            }
            if line.trim() == "Done when:" && done.is_none() {
                done = Some(i);
            }
            line
        })
        .collect();
    let first = match goals.as_slice() {
        [] => {
            if let Some(i) = done {
                issues.push(format!(
                    "line {}: Goal block: 'Done when:' without a 'Goal:' line",
                    i + 1
                ));
            }
            return false;
        }
        [_, second, ..] => {
            issues.push(format!(
                "line {}: Goal block: a second 'Goal:' line",
                second + 1
            ));
            return false;
        }
        [i] => *i,
    };
    let location = format!("line {}: Goal block:", first + 1);
    if lines[first][5..].trim().is_empty() {
        issues.push(format!("{location} the 'Goal:' line names no outcome"));
    }
    if !lines
        .get(first + 1)
        .is_some_and(|s| s.trim() == "Done when:")
    {
        issues.push(format!(
            "{location} 'Done when:' must be the line after 'Goal:'"
        ));
        return true;
    }
    let mut entry = false;
    for (i, line) in lines.iter().enumerate().skip(first + 2) {
        if line
            .strip_prefix("- ")
            .is_some_and(|s| !s.trim().is_empty())
        {
            entry = true;
        } else if !(entry && line.starts_with([' ', '\t']) && !line.trim().is_empty()) {
            if entry && line.trim() == "-" {
                issues.push(format!("line {}: Goal block: an empty '- ' entry", i + 1));
            }
            break;
        }
    }
    if !entry {
        issues.push(format!("{location} 'Done when:' lists no '- ' entry"));
    }
    true
}

pub(crate) fn check(name: &str, raw: &str) -> ResultData {
    let normalized = raw.replace('\r', "");
    let text = normalized.trim_end_matches('\n');
    if text.is_empty() {
        return Err((2, format!("kickoff is empty: {name}")));
    }
    let lines: Vec<_> = text.split('\n').collect();
    let mut issues = Vec::new();
    if !lines
        .iter()
        .take(3)
        .any(|s| matches!(*s, "Mode: spine" | "Mode: freeform"))
    {
        issues.push(
            "line 1: no 'Mode: spine' or 'Mode: freeform' line within the first 3 lines".into(),
        );
    }
    let rules = RegexSetBuilder::new(RULES.iter().map(|row| row.1))
        .case_insensitive(true)
        .build()
        .expect("static kickoff patterns");
    let mut count = 0;
    let mut start = 0;
    for end in 0..=lines.len() {
        if end < lines.len() && !lines[end].is_empty() {
            continue;
        }
        if end > start {
            count += 1;
            for index in rules.matches(&lines[start..end].join(" ")).iter() {
                let (rule, _, home) = RULES[index];
                issues.push(format!(
                    "line {}: restates {rule}, carried by {home}",
                    start + 1
                ));
            }
        }
        start = end + 1;
    }
    goal(&lines, &mut issues);
    let code = u8::from(!issues.is_empty());
    let verdict = if code == 0 {
        "adheres"
    } else {
        "does not adhere"
    };
    issues.insert(
        0,
        format!(
            "kickoff {verdict}: {name} ({} bytes, {count} paragraphs)",
            text.len()
        ),
    );
    Ok((code, issues.join("\n").into()))
}

pub(crate) fn run(command: &str, args: &[&str]) -> ResultData {
    match (command, args) {
        ("rules", []) => Ok((
            0,
            RULES
                .iter()
                .map(|(name, pattern, home)| format!("{name}\t{pattern}\t{home}"))
                .collect::<Vec<_>>()
                .join("\n")
                .into(),
        )),
        ("check", ["-"]) => {
            let mut raw = String::new();
            io::stdin()
                .read_to_string(&mut raw)
                .map_err(|_| (2, "cannot read kickoff".to_owned()))?;
            check("stdin", &raw)
        }
        ("check", [file]) if !file.starts_with('-') => {
            let bytes =
                std::fs::read(file).map_err(|_| (2, format!("kickoff not found: {file}")))?;
            check(file, &String::from_utf8_lossy(&bytes))
        }
        _ => Err((2, "usage: slopmeister kickoff <file> | - | --rules".into())),
    }
}

#[test]
fn empty_entry_points_to_the_item_after_continuations() {
    let (status, output) = check(
        "stdin",
        "Mode: spine\nGoal: example\nDone when:\n- first\n  more\n- ",
    )
    .unwrap();
    assert_eq!(status, 1);
    assert!(
        output
            .as_str()
            .unwrap()
            .ends_with("line 6: Goal block: an empty '- ' entry")
    );
}
