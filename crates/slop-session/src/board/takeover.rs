//! The operator's order to take over a worker whose manager's computer is gone.
use super::{Client, post::comparable, transport::Endpoint};
use crate::launch::timestamp_utc;
use serde_json::{Value, json};
use slop_core::api::state;
use std::path::Path;
use time::{Duration, OffsetDateTime};

const UNTIL: &str = "A yes counts until ";

/// Sorts like the time itself.
fn utc(at: OffsetDateTime) -> String {
    timestamp_utc(at).replace('T', " ").replace('Z', " UTC")
}

fn until(question: &Value) -> Option<&str> {
    let (_, end) = question["context"].as_str()?.rsplit_once(UNTIL)?;
    Some(end)
}

/// The launch command reads this answer. A pickup would delete it.
pub(super) fn held(question: &Value) -> bool {
    question["options"][0] == "Take over"
        && until(question).is_some_and(|end| end > utc(OffsetDateTime::now_utc()).as_str())
}

fn client(manager: &str) -> super::Result<Client<'_>> {
    Ok(Client {
        // On the local board every process of this user can answer.
        endpoint: Endpoint::resolve(Some("remote"), None)?,
        run: manager,
        environment: None,
    })
}

/// Refuses until the operator has pressed "Take over" on the phone. The first call posts the question.
/// It names both managers, the workspace and its last start, so a yes fits nothing else.
pub(crate) fn order(saved: &str, manager: &str, ws: &Path) -> Result<(), String> {
    let board = |e| {
        format!(
            "cannot ask the operator on the decision board: {e}. Without that answer nobody can take the worker over. Nothing was changed."
        )
    };
    let pending: Value = state::load(&crate::workspace::location(ws)?.join("pending.json"))
        .map_err(|_| "the last start of this worker is unknown. Nothing was changed.")?;
    let name = ws.file_name().unwrap_or_default().to_string_lossy();
    let now = OffsetDateTime::now_utc();
    let (now, last) = (utc(now), utc(now + Duration::hours(3)));
    let text = |end: &str| {
        json!({
            "title": format!("Shall {manager} take over the worker {name}?"),
            "context": format!(
                "The computer of {saved} does not answer. With your yes {manager} becomes the manager of this worker, restarts it and finishes its work. {saved} can get it back later.\n\nThe program cannot see if that computer is only asleep or offline. If it is, choose \"Leave it\".\n\nOnly a press on your phone counts, without a note.\n\nWorkspace: {}\nLast start: {}\n\n{UNTIL}{end}",
                ws.display(),
                pending["time"],
            ),
            "options": ["Take over", "Leave it"],
        })
    };
    let client = client(manager).map_err(board)?;
    let list = client.ask(json!({"op":"list"})).map_err(board)?;
    let asked = list["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|q| {
            until(q).is_some_and(|end| {
                now.as_str() < end
                    && end <= last.as_str()
                    && comparable((*q).clone()) == comparable(text(end))
            })
        });
    if asked.is_some_and(|q| q["state"] == "removed") {
        return Err(
            "the operator removed the question for this take-over. Nothing was changed.".into(),
        );
    }
    let question = text(asked.and_then(until).unwrap_or(&last));
    // The same text gives the same number. A question with an added picture has another one.
    let posted = client
        .post(json!({"op":"post","question":question}))
        .map_err(board)?;
    let number = &posted["number"];
    let row = client
        .ask(json!({"op":"read","number":number}))
        .map_err(board)?;
    let answer = &row["answer"];
    if answer.is_null() {
        return Err(format!(
            "question {number} waits for the operator on the decision board {}. Repeat this command after the answer, do not pick the answer up. Nothing was changed.",
            posted["url"].as_str().unwrap_or_default()
        ));
    }
    if answer["source"] != "phone" || answer["choice"] != 1 || answer["note"] != "" {
        // A yes on another device or with a note can be a slip, so the next run asks again. A "no" stays.
        let next = if answer["choice"] == 1 {
            done(manager, ws);
            "The next run asks again."
        } else {
            "The worker stays with its manager."
        };
        return Err(format!(
            "the operator did not order this take-over. The answer to question {number} is {}. Only \"Take over\" on the phone without a note counts. {next} Nothing was changed.",
            crate::repository::sanitize(&answer.to_string())
        ));
    }
    Ok(())
}

/// The order is used, or void because the old manager answered. The next take-over needs a new press.
pub(crate) fn done(manager: &str, ws: &Path) {
    let line = format!("\nWorkspace: {}\n", ws.display());
    let _ = client(manager).and_then(|c| {
        let list = c.ask(json!({"op":"list"}))?;
        for q in list["questions"].as_array().into_iter().flatten() {
            if held(q) && q["context"].as_str().is_some_and(|s| s.contains(&line)) {
                c.ask(json!({"op":"remove","number":q["number"]}))?;
            }
        }
        Ok(())
    });
}
