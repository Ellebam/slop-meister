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
        "close[- ]out at every|run (the |a )?close-out|\\b(harvest|dock) at every|run (the |a )?(harvest|`?[/$]dock[.,;:!`]*(\\s|$))",
        "dock, which the operator orders",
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
        "the project rules of Ikarus",
    ),
    (
        "task-check",
        "task check. before",
        "the project rules of Ikarus",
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

fn goal(lines: &[&str], issues: &mut Vec<String>) {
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
            return;
        }
        [_, second, ..] => {
            issues.push(format!(
                "line {}: Goal block: a second 'Goal:' line",
                second + 1
            ));
            return;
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
        return;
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
}

/// Puts a standing order exactly once below the goal block, or below the mode line without one.
pub(crate) fn order(text: &str, order: &str) -> String {
    let mut lines = Vec::new();
    for line in text.split('\n') {
        match line.trim().strip_prefix(order) {
            Some("") => drop(lines.pop_if(|l: &mut &str| l.trim().is_empty())),
            Some(rest) if rest.starts_with(' ') => lines.push(rest.trim_start()),
            _ => lines.push(line),
        }
    }
    let entry =
        |l: &&&str| l.starts_with("- ") || l.starts_with([' ', '\t']) && !l.trim().is_empty();
    let block = |l: &[&str]| {
        l[0].starts_with("Goal:") && l[1].trim() == "Done when:" && l[2].starts_with("- ")
    };
    let mut fenced = false;
    let goal = lines.windows(3).position(|l| {
        fenced ^= l[0].trim_start().starts_with("```");
        !fenced && block(l)
    });
    let at = goal
        .map(|i| i + 2 + lines[i + 2..].iter().take_while(entry).count())
        .or_else(|| Some(lines.iter().position(|l| l.trim().starts_with("Mode: "))? + 1))
        .unwrap_or(lines.len());
    let rest = lines.split_off(at);
    lines.extend(["", order]);
    if rest.first().is_some_and(|l| !l.trim().is_empty()) {
        lines.push("");
    }
    // The start check compares the saved kickoff without its last newlines.
    let text = [lines, rest].concat().join("\n");
    text.trim_end_matches('\n').into()
}

/// The ways a session can work. A kickoff names one in its first lines.
const MODES: [&str; 2] = ["spine", "freeform"];
/// The first lines of a kickoff can name the mode. Later ones can hold an example.
const HEAD: usize = 3;

pub(crate) fn spine(text: &str) -> bool {
    text.lines()
        .take(HEAD)
        .any(|line| mode(line) == Some("spine"))
}

fn modes() -> String {
    MODES.map(|m| format!("'Mode: {m}'")).join(" or ")
}

/// The mode that a line names. A note can stand behind it, as in `Mode: spine (ticket 5)`.
fn mode(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("Mode:")?;
    let name = rest.split_whitespace().next().unwrap_or_default();
    Some(name.trim_end_matches([',', '.', ';', ':']))
}

/// Refuses a mode that no session knows. A kickoff without the line is a freeform one.
pub(crate) fn known(text: &str) -> Result<(), String> {
    for line in text.lines().take(HEAD) {
        if mode(line).is_some_and(|name| !MODES.contains(&name)) {
            let mode = line.trim().trim_start_matches("Mode:").trim();
            let mode: String = mode.escape_default().take(40).collect();
            return Err(format!(
                "unknown mode '{mode}' in the kickoff, use {}",
                modes()
            ));
        }
    }
    Ok(())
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
        .filter_map(|s| s.strip_prefix("Mode: "))
        .any(|mode| MODES.contains(&mode))
    {
        issues.push(format!(
            "line 1: no {} line within the first 3 lines",
            modes()
        ));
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
        _ => Err((2, "usage: ikarus kickoff check <file> | -".into())),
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

#[test]
fn an_order_to_dock_at_each_step_is_found_under_both_names() {
    let found = |line: &str| {
        let text = format!("Mode: freeform\n\n{line}");
        format!("{:?}", check("k", &text)).contains("restates close-out")
    };
    for line in [
        "Run harvest at the end.",
        "Harvest at every step.",
        "Run /dock.",
        "Run the $dock now.",
        "Dock at every step.",
        "Run /dock: then report.",
        "Run `/dock`.",
    ] {
        assert!(found(line), "{line}");
    }
    for line in [
        "Run /dock-icon.svg through the check.",
        "Run /dock.svg through the check.",
        "Undock at every step.",
        "Dock the panel left.",
    ] {
        assert!(!found(line), "{line}");
    }
}

#[test]
fn only_a_named_mode_that_nobody_knows_is_refused() {
    for text in [
        "Mode: spine\n\nGo.",
        "Mode: freeform",
        "/sow\nMode: spine (ticket 5)",
        "Mode: spine, then report.",
        "Check it.",
        "One\nTwo\nThree\nMode: warp",
        "The mode: warp is a word in a sentence.",
    ] {
        assert_eq!(known(text), Ok(()), "{text}");
    }
    assert!(spine("/sow\nMode: spine (ticket 5)"));
    assert!(!spine("Mode: freeform\n\nAn example:\nMode: spine"));
    for mode in [
        "warp",
        "Spine",
        "autopilot",
        "spine-warp",
        "spine.warp",
        "spine+x",
        "",
    ] {
        let error = known(&format!("\nMode: {mode}\n\nGo.")).unwrap_err();
        let wanted = "in the kickoff, use 'Mode: spine' or 'Mode: freeform'";
        assert_eq!(error, format!("unknown mode '{mode}' {wanted}"));
    }
}

#[test]
fn standing_order_stands_once_below_the_block() {
    let block = "Mode: spine\nGoal: x\nDone when:\n- a\n  b\n- c";
    let fence = format!("```\nGoal: e\nDone when:\n- e\n```\n{block}");
    for (text, before, after) in [
        (block, block, ""),
        (&format!("{block}\nGo.\nEnd"), block, "\n\nEnd"),
        (&format!("{block}\n\nGo. Stop."), block, "\n\nStop."),
        ("Mode: spine\n\nGo.od Go.", "Mode: spine", "\n\nGo.od Go."),
        ("Mode: x\nGoal:\nY\n- z", "Mode: x", "\n\nGoal:\nY\n- z"),
        ("/harvest", "/harvest", ""),
        ("Mode: spine\nX\n\n\nGo.", "Mode: spine", "\n\nX"),
        (&format!("{fence}\nEnd"), &fence, "\n\nEnd"),
    ] {
        let once = order(text, "Go.");
        assert_eq!(once, format!("{before}\n\nGo.{after}"));
        assert_eq!(order(&once, "Go."), once);
    }
}
