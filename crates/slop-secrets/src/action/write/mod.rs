use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["action", "jira-write"],
        flags: &[],
    },
    Command {
        path: &["action", "confluence-write"],
        flags: &[],
    },
];

#[cfg(test)]
mod tests;
use super::{
    profile::{INVALID, hash, issue, number},
    transport::Result,
};
use regex::Regex;
use serde_json::{Value, json};
use slop_core::api::hex;
use std::sync::LazyLock;

static TIMESTAMP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}[+-]\d{4}$").unwrap());
static PROJECT_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[A-Z][A-Z0-9_]{0,254}$").unwrap());
const RESPONSE: &str = "RESPONSE_INVALID";
const CHANGED: &str = "CONTENT_CHANGED";
const MAX_TARGETS: usize = 3;
const LIMIT: usize = 32768;

fn items(body: &str) -> Result<Vec<Value>> {
    let value: Value = serde_json::from_str(body).map_err(|_| INVALID)?;
    let entries = match value {
        Value::Array(a) => a,
        v => vec![v],
    };
    if entries.is_empty() || entries.len() > MAX_TARGETS || !entries.iter().all(Value::is_object) {
        return Err(INVALID);
    }
    Ok(entries)
}
fn timestamp(input: &str) -> bool {
    TIMESTAMP.is_match(input) && input.is_ascii()
}
pub(super) fn validate(action: &str, a: &[String]) -> Result<()> {
    if a.len() < 4
        || a.iter().any(|s| {
            s.trim().is_empty() || s.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\t'))
        })
        || a.iter().map(|s| s.chars().count()).sum::<usize>() > LIMIT
    {
        return Err(INVALID);
    }
    let jira = action == "jira-write";
    let forms = match (action, a[0].as_str()) {
        ("jira-write", "--create")
            if a.len() == 4 && a[2] == "--fields" && PROJECT_KEY.is_match(&a[1]) =>
        {
            return items(&a[3]).map(|_| ());
        }
        ("confluence-write", "--create-page")
            if a.len() == 4 && a[2] == "--pages" && number(&a[1]) =>
        {
            for p in items(&a[3])? {
                if p.as_object().unwrap().len() != 2
                    || ["title", "body"]
                        .iter()
                        .any(|k| p[k].as_str().is_none_or(|s| s.trim().is_empty()))
                {
                    return Err(INVALID);
                }
            }
            return Ok(());
        }
        ("jira-write", "--update")
            if serde_json::from_str::<Value>(&a[3]).is_ok_and(|v| v.is_object()) =>
        {
            "--fields"
        }
        ("jira-write", "--comment") | ("confluence-write", "--update-page" | "--comment-page") => {
            "--body"
        }
        ("jira-write", "--transition") => "--to",
        ("jira-write", "--link")
            if a.len() == 8
                && a[4] == "--to-issue"
                && issue(&a[1])
                && issue(&a[5])
                && a[1] != a[5] =>
        {
            "--type"
        }
        _ => return Err(INVALID),
    };
    let link = forms == "--type";
    if a[2] != forms
        || a.len() != if link { 8 } else { 6 }
        || a[a.len() - 2] != if jira { "--if-updated" } else { "--if-version" }
    {
        return Err(INVALID);
    }
    let keys = targets(a);
    let guards = a.last().unwrap().split(',').collect::<Vec<_>>();
    if keys.len() > MAX_TARGETS
        || keys.len() != guards.len()
        || keys.iter().enumerate().any(|(i, k)| {
            keys[..i].contains(k)
                || if jira {
                    !issue(k) || !timestamp(guards[i])
                } else {
                    !number(k) || guards[i].len() > 10 || !number(guards[i])
                }
        })
    {
        return Err(INVALID);
    }
    Ok(())
}
fn targets(a: &[String]) -> Vec<&str> {
    if a[0] == "--link" {
        vec![&a[1], &a[5]]
    } else {
        a[1].split(',').collect()
    }
}
fn storage(body: &str) -> Value {
    json!({"storage":{"value":body,"representation":"storage"}})
}
fn updated(doc: &Value, key: &str) -> Result<String> {
    if doc["key"] != key {
        return Err(RESPONSE);
    }
    doc["fields"]["updated"]
        .as_str()
        .filter(|s| timestamp(s))
        .map(String::from)
        .ok_or(RESPONSE)
}
fn transition(doc: &Value, name: &str) -> Result<Value> {
    let found = doc["transitions"]
        .as_array()
        .ok_or(RESPONSE)?
        .iter()
        .filter(|t| t["name"] == name || t["to"]["name"] == name)
        .collect::<Vec<_>>();
    if found.len() != 1 || !found[0]["id"].is_string() {
        return Err("SELECTOR_UNAVAILABLE");
    }
    Ok(json!({"transition":{"id":found[0]["id"]}}))
}

pub(super) fn apply(
    action: &str,
    a: &[String],
    mut send: impl FnMut(&str, &str, Option<&Value>) -> Result<Value>,
) -> Result<Value> {
    validate(action, a)?;
    let jira = action == "jira-write";
    let mode = a[0].as_str();
    let mut planned = vec![];
    let value = &a[3];
    let mut link = false;
    for (key, guard) in targets(a).into_iter().zip(a.last().unwrap().split(',')) {
        let path = if jira {
            format!("rest/api/2/issue/{key}")
        } else {
            format!("rest/api/content/{key}")
        };
        if mode == "--create" {
            for mut fields in items(value)? {
                fields["project"] = json!({"key":key});
                planned.push((
                    key,
                    "POST",
                    "rest/api/2/issue".into(),
                    json!({"fields":fields}),
                ));
            }
            break;
        }
        let query = if jira {
            "fields=updated"
        } else {
            "expand=version,space"
        };
        let doc = send("GET", &format!("{path}?{query}"), None)?;
        if mode == "--create-page" {
            let space = doc["space"]["key"].as_str().ok_or(RESPONSE)?;
            if doc["id"] != key {
                return Err(RESPONSE);
            }
            for page in items(value)? {
                let body = storage(page["body"].as_str().ok_or(INVALID)?);
                let payload = json!({
                    "type":"page", "title":page["title"], "space":{"key":space},
                    "ancestors":[{"id":key}], "body":body
                });
                planned.push((key, "POST", "rest/api/content".into(), payload));
            }
            break;
        }
        if jira {
            let now = updated(&doc, key)?;
            if now[..19] != guard[..19] || now[23..] != guard[23..] {
                return Err(CHANGED);
            }
        } else if doc["id"] != key
            || doc["version"]["number"]
                .as_u64()
                .ok_or(RESPONSE)?
                .to_string()
                != guard
        {
            return Err(CHANGED);
        }
        let entry = match mode {
            "--update" => (
                key,
                "PUT",
                path,
                json!({"fields":serde_json::from_str::<Value>(value).map_err(|_|INVALID)?}),
            ),
            "--comment" => (
                key,
                "POST",
                format!("{path}/comment"),
                json!({"body":value}),
            ),
            "--transition" => {
                let path = format!("{path}/transitions");
                let payload = transition(&send("GET", &path, None)?, value)?;
                (key, "POST", path, payload)
            }
            "--link" => {
                if link {
                    continue;
                }
                link = true;
                (
                    key,
                    "POST",
                    "rest/api/2/issueLink".into(),
                    json!({"type":{"name":value},"inwardIssue":{"key":key},"outwardIssue":{"key":a[5]}}),
                )
            }
            "--comment-page" => (
                key,
                "POST",
                "rest/api/content".into(),
                json!({"type":"comment","container":{"type":"page","id":key},"body":storage(value)}),
            ),
            "--update-page" => (
                key,
                "PUT",
                path,
                json!({"type":"page","id":key,"title":doc["title"].as_str().ok_or(RESPONSE)?,
                "version":{"number":guard.parse::<u64>().map_err(|_|INVALID)?+1},"body":storage(value)}),
            ),
            _ => return Err(INVALID),
        };
        planned.push(entry);
    }
    let mut written = Vec::new();
    for (key, method, path, body) in planned {
        let mut line = json!({"target":key,"payload_sha256":hash(body.to_string().as_bytes())});
        let response = match send(method, &path, Some(&body)) {
            Ok(doc) => doc,
            Err(error) => {
                return Ok(
                    json!({"result":"WRITE_INCOMPLETE","written":written,"failed":{"target":key,"error":error}}),
                );
            }
        };
        if jira {
            let actual = if mode == "--create" {
                response["key"]
                    .as_str()
                    .filter(|s| issue(s))
                    .inspect(|k| line["created"] = (*k).into())
            } else {
                Some(key)
            };
            if let Some(k) = actual
                && let Ok(v) = send("GET", &format!("rest/api/2/issue/{k}?fields=updated"), None)
                    .and_then(|d| updated(&d, k))
            {
                line["updated"] = v.into();
            } else {
                line["version_unconfirmed"] = true.into()
            }
        } else if let Some(id) = response["id"].as_str().filter(|v| number(v))
            && (mode != "--update-page" || id == key)
            && response["version"]["number"]
                .as_u64()
                .is_some_and(|v| v > 0)
            && (mode != "--update-page"
                || response["version"]["number"] == body["version"]["number"])
        {
            line["version"] = response["version"]["number"].clone();
            if mode != "--update-page" {
                line["created"] = id.into()
            }
        } else {
            line["version_unconfirmed"] = true.into()
        }
        written.push(line);
    }
    Ok(json!({"result":if jira{"JIRA_WRITE_PASS"}else{"CONFLUENCE_WRITE_PASS"},"written":written}))
}

pub(super) fn checked(
    action: &str,
    a: &[String],
    status: Option<i32>,
    result: Value,
) -> Result<Value> {
    let invalid = "INVALID_RECEIPT";
    let success = if action == "jira-write" {
        "JIRA_WRITE_PASS"
    } else {
        "CONFLUENCE_WRITE_PASS"
    };
    let expected = match a[0].as_str() {
        "--create" | "--create-page" => vec![a[1].as_str(); items(&a[3])?.len()],
        "--link" => vec![a[1].as_str()],
        _ => targets(a),
    };
    let written = result["written"].as_array().ok_or(invalid)?;
    if written.len() > expected.len() {
        return Err(invalid);
    }
    for (line, key) in written.iter().zip(&expected) {
        let digest = line["payload_sha256"].as_str().ok_or(invalid)?;
        if line["target"] != *key
            || !hex::is_hex(digest, 64)
            || !(line["version_unconfirmed"] == true
                || line["updated"].as_str().is_some_and(timestamp)
                || line["version"].is_u64())
        {
            return Err(invalid);
        }
    }
    let complete = written.len() == expected.len();
    let valid = if complete {
        status == Some(0) && result["result"] == success
    } else {
        status == Some(1)
            && result["result"] == "WRITE_INCOMPLETE"
            && result["failed"]["target"] == expected[written.len()]
    };
    valid.then_some(result).ok_or(invalid)
}
