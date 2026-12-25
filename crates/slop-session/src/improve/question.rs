//! The words of a question. It shows the exact change and says where its numbers come from.
use super::{case::Case, numbers::Number};
use serde_json::{Value, json};

/// The most that the board takes.
const LIMIT: usize = 4000;
/// Room for the numbers, which are missing when the question is checked before its trial.
const NUMBERS: usize = 200;

pub(super) const YES: u64 = 1;

/// A fence that the text cannot close.
fn block(text: &str) -> String {
    let mut fence = "```".to_owned();
    while text.contains(&fence) {
        fence.push('`');
    }
    format!("{fence}\n{}\n{fence}", text)
}

fn percent(chance: f64) -> String {
    let part = match chance {
        p if p < 0.001 => "under 0.1 %".into(),
        p => format!("{:.1} %", p * 100.0),
    };
    format!("\n- Chance alone gives such a gain in {part} of cases.")
}

fn numbers(round: &Value) -> String {
    let chance = round["chance"].as_f64().map(percent);
    let row = |name: &str, side: &Value| {
        format!(
            "- {name}: {} of {} tasks solved, {} failed runs, {} new tokens per run",
            side["solved"], side["runs"], side["errors"], side["new_tokens"]
        )
    };
    format!(
        "{}\n{}{}",
        row("Old text", &round["old"]),
        row("New text", &round["new"]),
        chance.unwrap_or_default()
    )
}

fn cost(round: &Value) -> String {
    let count = |key: &str| round["cost"][key].as_u64().unwrap_or_default();
    format!(
        "This comparison took {} tokens and {} seconds.",
        count("tokens"),
        count("seconds")
    )
}

/// What a press does. Only a confirmed device can order the change itself.
fn effect(local: bool, does: &str) -> String {
    if local {
        format!(
            "Any program of this user can press a button on this local board. So a yes only shows the change and its place, and you {does} yourself."
        )
    } else {
        format!(
            "A yes from your confirmed phone or computer, without a note, lets Ikarus {does}. It changes nothing else, and only when the file is still the same. Any other yes only shows the change."
        )
    }
}

fn post(title: &str, context: String, options: [&str; 2], limit: usize) -> Result<Value, String> {
    if context.contains('\0') {
        return Err("the case holds a character that the board refuses".into());
    }
    let length = context.chars().count();
    if length > limit {
        return Err(format!(
            "the question would have {length} characters, at most {limit} fit. Shorten the problem, the quotes, the change or the task"
        ));
    }
    Ok(json!({"title": title, "context": context, "options": options}))
}

pub(super) fn ask(case: &Case, round: &Value, local: bool) -> Result<Value, String> {
    let quotes: Vec<_> = case
        .quotes
        .iter()
        .map(|q| format!("- {}: \"{}\"", q.source, q.text.trim()))
        .collect();
    let solved: Vec<_> = case
        .expect
        .iter()
        .map(|e| {
            let lacks = if e.lacks.is_empty() {
                String::new()
            } else {
                format!(" and not {:?}", e.lacks)
            };
            format!("- `{}` has {:?}{lacks}", e.file, e.has)
        })
        .collect();
    let rule = match case.number {
        Number::Solved => {
            "The case counts solved tasks. With 8 runs on each side only these results count as a gain: 0 to 4 or more, 1 to 6, 2 to 7, 3 to 8 and 4 to 8."
        }
        Number::Tokens => {
            "The case counts new tokens. They must fall by 20 % or more, with a chance under 5 %."
        }
    };
    let context = format!(
        "**Problem:** {}\n\n{}\n\n**Change in** `{}`\n\nBefore:\n{}\n\nAfter:\n{}\n\n**Numbers from made-up work**\n\n{}\n\n{rule} {}\n\n**The task:** {}\n\nSolved means:\n{}\n\nThe same session wrote the change and this task, so look at both.\n\n{}",
        case.problem.trim(),
        quotes.join("\n"),
        case.target.display(),
        block(&case.old),
        block(&case.new),
        numbers(round),
        cost(round),
        case.task.trim(),
        solved.join("\n"),
        effect(local, "put it in"),
    );
    post(
        "Shall one instruction change, because a problem keeps coming back?",
        context,
        ["Yes, change this text", "No, leave it"],
        LIMIT - if round.is_null() { NUMBERS } else { 0 },
    )
}

pub(super) fn ask_back(case: &Case, round: &Value, local: bool) -> Result<Value, String> {
    let context = format!(
        "You agreed to a change for this problem: {}\n\nThe same comparison ran again, and the clear gain is gone.\n\n{}\n\n{}\n\n**Take back in** `{}`\n\nNow:\n{}\n\nAgain as before:\n{}\n\n{}",
        case.problem.trim(),
        numbers(round),
        cost(round),
        case.target.display(),
        block(&case.new),
        block(&case.old),
        effect(local, "take it back"),
    );
    post(
        "Shall an earlier change go away again, because its gain is gone?",
        context,
        ["Yes, take it back", "No, keep it"],
        LIMIT,
    )
}
