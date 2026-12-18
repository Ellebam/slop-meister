use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["action", "jira-read"],
        flags: &[("plot", 1)],
    },
    Command {
        path: &["action", "confluence-read"],
        flags: &[("plot", 1)],
    },
    Command {
        path: &["action", "asc-read"],
        flags: &[("plot", 1)],
    },
];

mod asc;
pub(super) use asc::token;

use super::{
    profile::{INVALID, field, issue, number},
    transport::Result,
};
use serde_json::{Value, json};
const RESPONSE: &str = "RESPONSE_INVALID";

fn encode(s: &str) -> String {
    s.bytes()
        .map(|c| {
            if c.is_ascii_alphanumeric() || b"-._~".contains(&c) {
                (c as char).to_string()
            } else {
                format!("%{c:02X}")
            }
        })
        .collect()
}
fn page<'a>(input: &'a str, origin: &str) -> Result<&'a str> {
    if number(input) {
        return Ok(input);
    }
    let path = input
        .strip_prefix(origin.trim_end_matches('/'))
        .ok_or(INVALID)?;
    let id = if let Some(value) = path.strip_prefix("/pages/viewpage.action?pageId=") {
        value
    } else {
        let parts = path.split('/').collect::<Vec<_>>();
        match parts.as_slice() {
            ["", "spaces", _, "pages", id, ..] => *id,
            _ => return Err(INVALID),
        }
    };
    number(id).then_some(id).ok_or(INVALID)
}

pub(super) fn path(data: &Value, args: &[String]) -> Result<String> {
    if args.is_empty()
        || args.len() > 64
        || args
            .iter()
            .any(|a| a.is_empty() || a.len() > 4096 || a.contains(char::is_control))
    {
        return Err(INVALID);
    }
    let service = field(data, "action")?;
    let mode = args[0].as_str();
    let mut tail = &args[1..];
    let mut take = || {
        let (value, rest) = tail.split_first().ok_or(INVALID)?;
        tail = rest;
        Ok::<_, &'static str>(value.as_str())
    };
    let mut route = match (service, mode) {
        ("jira-read", "--issue") => {
            let key = take()?;
            if !issue(key) {
                return Err(INVALID);
            }
            format!("rest/api/2/issue/{key}")
        }
        ("jira-read", "--issues") => {
            let keys = take()?.split(',').collect::<Vec<_>>();
            if keys.len() > 50 || !keys.iter().all(|k| issue(k)) {
                return Err(INVALID);
            }
            format!(
                "rest/api/2/search?jql={}",
                encode(&format!("key in ({})", keys.join(",")))
            )
        }
        ("jira-read", "--projects") => "rest/api/2/project".into(),
        ("jira-read", "--boards") => "rest/agile/1.0/board".into(),
        ("jira-read", "--sprints") => {
            let id = take()?;
            if !number(id) {
                return Err(INVALID);
            }
            format!("rest/agile/1.0/board/{id}/sprint")
        }
        ("jira-read", "--permissions") => {
            format!("rest/api/2/mypermissions?projectKey={}", encode(take()?))
        }
        ("jira-read", "--backlog") => format!(
            "rest/api/2/search?jql={}",
            encode(field(data, "backlog_jql")?)
        ),
        ("jira-read", "--find") => "rest/api/2/search".into(),
        ("confluence-read", "--page") => format!(
            "rest/api/content/{}?expand=version,body.storage,space",
            page(take()?, field(data, "origin")?)?
        ),
        ("confluence-read", "--spaces") => "rest/api/space".into(),
        ("confluence-read", "--pages-in-space") => {
            format!("rest/api/content?type=page&spaceKey={}", encode(take()?))
        }
        ("confluence-read", "--children" | "--permissions") => {
            let id = take()?;
            if !number(id) {
                return Err(INVALID);
            }
            if mode == "--children" {
                format!("rest/api/content/{id}/child/page")
            } else {
                format!("rest/api/content/{id}/restriction/byOperation")
            }
        }
        ("confluence-read", "--search" | "--title") => {
            let key = if mode == "--title" { "title" } else { "text" };
            format!(
                "rest/api/content/search?cql={}",
                encode(&format!("type=page AND {key} ~ {}", json!(take()?)))
            )
        }
        ("confluence-read", "--latest-edited") => format!(
            "rest/api/content/search?cql={}&limit=1",
            encode("type=page AND contributor=currentUser() ORDER BY lastmodified DESC")
        ),
        ("asc-read", _) => {
            let app = field(data, "app_id")?;
            match mode {
                "--builds" => format!("v1/builds?filter%5Bapp%5D={app}&sort=-uploadedDate"),
                "--feedback" => {
                    format!("v1/apps/{app}/betaFeedbackScreenshotSubmissions?sort=-createdDate")
                }
                "--releases" => format!("v1/apps/{app}/appStoreVersions?include=build"),
                _ => return Err(INVALID),
            }
        }
        _ => return Err(INVALID),
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut clauses = Vec::new();
    for pair in tail.chunks(2) {
        let [key, v] = pair else { return Err(INVALID) };
        if !seen.insert(key) {
            return Err(INVALID);
        }
        let param = match key.as_str() {
            "--limit" if number(v) && v.parse::<u32>().is_ok_and(|n| n <= 50) => {
                if service == "jira-read" {
                    "maxResults"
                } else {
                    "limit"
                }
            }
            "--start" if (v == "0" || number(v)) && service != "asc-read" => {
                if service == "jira-read" {
                    "startAt"
                } else {
                    "start"
                }
            }
            "--project" | "--summary" | "--text" | "--component" | "--label" | "--assignee"
            | "--parent"
                if mode == "--find" =>
            {
                let name = if key == "--label" {
                    "labels"
                } else {
                    &key[2..]
                };
                let op = if matches!(name, "summary" | "text") {
                    "~"
                } else {
                    "="
                };
                clauses.push(format!("{name} {op} {}", json!(v)));
                continue;
            }
            "--name" if mode == "--boards" => "name",
            "--project" if mode == "--boards" => "projectKeyOrId",
            "--state" if mode == "--sprints" => "state",
            _ => return Err(INVALID),
        };
        route.push(if route.contains('?') { '&' } else { '?' });
        route.push_str(&format!("{param}={}", encode(v)));
    }
    if mode == "--find" {
        if clauses.is_empty() {
            return Err(INVALID);
        }
        route.push(if route.contains('?') { '&' } else { '?' });
        route.push_str(&format!("jql={}", encode(&clauses.join(" AND "))));
    }
    Ok(route)
}

pub(super) fn identify(data: &Value, mut get: impl FnMut(&str) -> Result<Value>) -> Result<()> {
    let valid = match field(data, "action")? {
        "jira-read" | "jira-write" => get("rest/api/2/myself")?["name"] == data["expected_user"],
        "confluence-read" | "confluence-write" => {
            let user = get("rest/api/user/current")?;
            user["username"] == data["expected_user"] && user["type"] == "known"
        }
        "asc-read" => {
            get(&format!("v1/apps/{}", field(data, "app_id")?))?["data"]["id"] == data["app_id"]
        }
        _ => false,
    };
    valid.then_some(()).ok_or("IDENTITY_MISMATCH")
}
pub(super) fn fetch(
    data: &Value,
    args: &[String],
    mut get: impl FnMut(&str) -> Result<Value>,
) -> Result<Value> {
    let route = path(data, args)?;
    identify(data, &mut get)?;
    let doc = get(&route)?;
    let result = json!({"operation":&args[0][2..],"data":doc});
    checked(data, args, result)
}

pub(super) fn checked(data: &Value, args: &[String], mut result: Value) -> Result<Value> {
    let doc = &result["data"];
    let code = match field(data, "action")? {
        "jira-read" => "JIRA_CONTEXT_PASS",
        "confluence-read" => "CONFLUENCE_FETCH_PASS",
        "asc-read" => "ASC_READ_PASS",
        _ => return Err(INVALID),
    };
    if (result.get("result").is_some() && result["result"] != code)
        || result["operation"] != args[0][2..]
        || (!doc.is_object() && !doc.is_array())
        || (code == "ASC_READ_PASS" && !doc["data"].is_array())
        || (matches!(args[0].as_str(), "--issues" | "--find" | "--backlog")
            && !doc["issues"].is_array())
        || (code == "CONFLUENCE_FETCH_PASS"
            && !matches!(args[0].as_str(), "--page" | "--permissions")
            && !doc["results"].is_array())
        || (args[0] == "--issue" && (doc["key"] != args[1] || !doc["fields"].is_object()))
        || (args[0] == "--page"
            && (doc["id"] != page(&args[1], field(data, "origin")?)?
                || !doc["version"]["number"].is_u64()))
    {
        return Err(RESPONSE);
    }
    result["result"] = code.into();
    Ok(result)
}

#[test]
fn recorded_reads_check_identity_and_fixed_targets() {
    for (action, mode, key, who, doc, expected) in [
        (
            "jira-read",
            "--issue",
            "DEMO-1",
            json!({"name":"reader"}),
            json!({"key":"DEMO-1","fields":{}}),
            "rest/api/2/issue/DEMO-1",
        ),
        (
            "confluence-read",
            "--page",
            "90",
            json!({"username":"reader","type":"known"}),
            json!({"id":"90","version":{"number":4}}),
            "rest/api/content/90?expand=version,body.storage,space",
        ),
        (
            "asc-read",
            "--builds",
            "",
            json!({"data":{"id":"3"}}),
            json!({"data":[]}),
            "v1/builds?filter%5Bapp%5D=3&sort=-uploadedDate",
        ),
    ] {
        let data = json!({"action":action,"origin":"https://example.invalid","app_id":"3","expected_user":"reader"});
        let args = [mode, key]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect::<Vec<_>>();
        let mut paths = Vec::new();
        let reply = fetch(&data, &args, |path| {
            paths.push(path.to_owned());
            Ok(if paths.len() == 1 {
                who.clone()
            } else {
                doc.clone()
            })
        })
        .unwrap();
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[1], expected);
        assert_eq!(reply["data"], doc);
        let mut calls = 0;
        assert_eq!(
            fetch(&data, &args, |_| {
                calls += 1;
                Ok(json!({}))
            }),
            Err("IDENTITY_MISMATCH")
        );
        assert_eq!(calls, 1);
        assert_eq!(fetch(&data, &args, |_| Ok(who.clone())), Err(RESPONSE));
        assert!(fetch(&data, &[mode.into(), "../other".into()], |_| panic!()).is_err());
    }
}
