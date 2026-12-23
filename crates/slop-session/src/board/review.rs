//! The question that lets the operator allow one more review with one press.
use super::{BAD, Client, transport::Endpoint};
use serde_json::{Value, json};
use std::path::Path;

/// It waits for no decision that holds the task, so it does not hold back a redispatch.
pub(super) fn is(question: &Value) -> bool {
    question["actions"][0]["kind"] == "review"
}

/// Takes back the open review questions of this session, all or those of one stage, and posts the new one.
pub fn replace(ws: &Path, stage: Option<&str>, question: Option<Value>) -> Result<Value, String> {
    let handle = std::env::var("ORCA_TERMINAL_HANDLE").map_err(|_| "no Orca terminal")?;
    let run = crate::mail::inbox::current(ws, &handle)?;
    let client = Client {
        endpoint: Endpoint::resolve(None, None)?,
        run: &run,
        environment: None,
    };
    let list = client.ask(json!({"op":"list"}))?;
    for old in list["questions"].as_array().ok_or(BAD)? {
        // An answer that the worker has not taken yet is no longer open.
        if is(old)
            && old["state"] != "answered"
            && stage.is_none_or(|s| old["actions"][0]["target"]["stage"] == s)
        {
            client.ask(json!({"op":"withdraw","number":old["number"]}))?;
        }
    }
    match question {
        Some(q) => Ok(client.post(json!({"op":"post","question":q}))?),
        None => Ok(Value::Null),
    }
}
