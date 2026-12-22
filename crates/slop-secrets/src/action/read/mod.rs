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
#[cfg(test)]
mod tests;
pub(super) use asc::{save_screenshots, token};

use super::{
    profile::{INVALID, field, issue, number},
    transport::Result,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const RESPONSE: &str = "RESPONSE_INVALID";
const SELECTOR: &str = "SELECTOR_UNAVAILABLE";
const RELATED_LIMIT: &str = "RELATED_LIMIT";
const SPRINT_SCHEMA: &str = "com.pyxis.greenhopper.jira:gh-sprint";
const EPIC_SCHEMA: &str = "com.pyxis.greenhopper.jira:gh-epic-link";
const RANK_SCHEMA: &str = "com.pyxis.greenhopper.jira:gh-lexo-rank";
const PARENT_LINK_SCHEMA: &str = "com.atlassian.jpo:jpo-custom-field-parent";
const CANDIDATE_FIELDS: &str =
    "summary,issuetype,status,assignee,priority,labels,components,parent,updated,issuelinks";
const MAX_LIMIT: u32 = 100;
const ASC_MAX_LIMIT: u32 = 50;
const DEFAULT_LIMIT: &str = "25";
const MAX_KEYS: usize = 50;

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

fn split_keys(raw: &str) -> Result<Vec<&str>> {
    let keys = raw.split(',').collect::<Vec<_>>();
    if keys.is_empty() || keys.len() > MAX_KEYS || !keys.iter().all(|k| issue(k)) {
        return Err(INVALID);
    }
    Ok(keys)
}

fn parse_related(raw: &str) -> Result<Vec<&'static str>> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for item in raw.split(',') {
        let kind = match item {
            "links" => "links",
            "children" => "children",
            "parent" => "parent",
            _ => return Err(INVALID),
        };
        if !seen.insert(kind) {
            return Err(INVALID);
        }
        out.push(kind);
    }
    if out.is_empty() {
        return Err(INVALID);
    }
    Ok(out)
}

enum Clause<'a> {
    Fixed(String),
    Sprint(&'a str),
    Epic(&'a str),
    Board(&'a str),
}

struct Parsed<'a> {
    service: &'a str,
    mode: &'a str,
    key: Option<&'a str>,
    route: String,
    clauses: Vec<Clause<'a>>,
    order: Option<&'a str>,
    related: Option<Vec<&'static str>>,
}

fn append_param(route: &mut String, param: &str, value: &str) {
    route.push(if route.contains('?') { '&' } else { '?' });
    route.push_str(&format!("{param}={value}"));
}

fn take<'a>(tail: &mut &'a [String]) -> Result<&'a str> {
    let (value, rest) = tail.split_first().ok_or(INVALID)?;
    *tail = rest;
    Ok(value.as_str())
}

fn parse<'a>(data: &'a Value, args: &'a [String]) -> Result<Parsed<'a>> {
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
    let mut key_arg = None;
    let mut route = match (service, mode) {
        ("jira-read", "--issue") => {
            let key = take(&mut tail)?;
            if !issue(key) {
                return Err(INVALID);
            }
            key_arg = Some(key);
            format!("rest/api/2/issue/{key}")
        }
        ("jira-read", "--issues") => {
            let keys = split_keys(take(&mut tail)?)?;
            format!(
                "rest/api/2/search?jql={}",
                encode(&format!("key in ({})", keys.join(",")))
            )
        }
        ("jira-read", "--projects") => "rest/api/2/project".into(),
        ("jira-read", "--boards") => "rest/agile/1.0/board".into(),
        ("jira-read", "--sprints") => {
            let id = take(&mut tail)?;
            if !number(id) {
                return Err(INVALID);
            }
            format!("rest/agile/1.0/board/{id}/sprint")
        }
        ("jira-read", "--permissions") => {
            format!(
                "rest/api/2/mypermissions?projectKey={}",
                encode(take(&mut tail)?)
            )
        }
        ("jira-read", "--backlog") => {
            let jql = data
                .get("backlog_jql")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty() && v.len() <= 2048 && !v.contains(char::is_control))
                .ok_or("CONFIG_INVALID: backlog_jql is not configured in profile")?;
            format!(
                "rest/api/2/search?jql={}&fields={CANDIDATE_FIELDS}",
                encode(jql)
            )
        }
        ("jira-read", "--find") => format!("rest/api/2/search?fields={CANDIDATE_FIELDS}"),
        ("confluence-read", "--page") => format!(
            "rest/api/content/{}?expand=version,body.storage,space",
            page(take(&mut tail)?, field(data, "origin")?)?
        ),
        ("confluence-read", "--spaces") => "rest/api/space".into(),
        ("confluence-read", "--pages-in-space") => {
            format!(
                "rest/api/content?type=page&spaceKey={}",
                encode(take(&mut tail)?)
            )
        }
        ("confluence-read", "--children" | "--permissions") => {
            let id = take(&mut tail)?;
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
                encode(&format!(
                    "type=page AND {key} ~ {}",
                    json!(take(&mut tail)?)
                ))
            )
        }
        ("confluence-read", "--latest-edited") => format!(
            "rest/api/content/search?cql={}&limit=1",
            encode("type=page AND contributor=currentUser() ORDER BY lastmodified DESC")
        ),
        ("asc-read", _) => {
            let app = field(data, "app_id")?;
            let include = asc::include(mode);
            match mode {
                "--builds" => format!(
                    "v1/builds?filter%5Bapp%5D={app}&sort=-uploadedDate&include={include}&limit%5BbetaBuildLocalizations%5D=50"
                ),
                "--feedback" => format!(
                    "v1/apps/{app}/betaFeedbackScreenshotSubmissions?sort=-createdDate&include={include}"
                ),
                "--releases" => format!("v1/apps/{app}/appStoreVersions?include={include}"),
                _ => return Err(INVALID),
            }
        }
        _ => return Err(INVALID),
    };

    let mut seen = BTreeSet::new();
    let mut clauses = Vec::new();
    let mut order = None;
    let mut related = None;
    let mut has_limit = false;
    let max_limit = if service == "asc-read" {
        ASC_MAX_LIMIT
    } else {
        MAX_LIMIT
    };

    while !tail.is_empty() {
        let flag = take(&mut tail)?;
        if !seen.insert(flag) {
            return Err(INVALID);
        }
        if service == "jira-read" && mode == "--issue" && flag == "--related" {
            let parsed = if tail.first().is_some_and(|next| !next.starts_with("--")) {
                parse_related(take(&mut tail)?)?
            } else {
                vec!["links", "children", "parent"]
            };
            related = Some(parsed);
            continue;
        }
        let v = take(&mut tail)?;
        let param = match flag {
            "--limit" if number(v) && v.parse::<u32>().is_ok_and(|n| n <= max_limit) => {
                has_limit = true;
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
            "--text" | "--summary" | "--project" | "--component" | "--label"
                if service == "jira-read" && mode == "--find" =>
            {
                let name = if flag == "--label" {
                    "labels"
                } else {
                    &flag[2..]
                };
                let op = if matches!(name, "summary" | "text") {
                    "~"
                } else {
                    "="
                };
                clauses.push(Clause::Fixed(format!("{name} {op} {}", json!(v))));
                continue;
            }
            "--status-category" if service == "jira-read" && mode == "--find" => {
                let id = match v {
                    "todo" => "2",
                    "in-progress" => "4",
                    "done" => "3",
                    _ => return Err(INVALID),
                };
                clauses.push(Clause::Fixed(format!("statusCategory = {id}")));
                continue;
            }
            "--assignee" if service == "jira-read" && mode == "--find" => {
                let expr = match v {
                    "me" => "assignee = currentUser()".into(),
                    "none" => "assignee is EMPTY".into(),
                    _ => format!("assignee = {}", json!(v)),
                };
                clauses.push(Clause::Fixed(expr));
                continue;
            }
            "--sprint"
                if service == "jira-read" && mode == "--find" && (v == "open" || number(v)) =>
            {
                clauses.push(Clause::Sprint(v));
                continue;
            }
            "--epic" if service == "jira-read" && mode == "--find" && issue(v) => {
                clauses.push(Clause::Epic(v));
                continue;
            }
            "--parent" if service == "jira-read" && mode == "--find" && issue(v) => {
                clauses.push(Clause::Fixed(format!("parent = {}", json!(v))));
                continue;
            }
            "--board" if service == "jira-read" && mode == "--find" && number(v) => {
                clauses.push(Clause::Board(v));
                continue;
            }
            "--filter" if service == "jira-read" && mode == "--find" && number(v) => {
                clauses.push(Clause::Fixed(format!("filter = {v}")));
                continue;
            }
            "--keys" if service == "jira-read" && mode == "--find" => {
                let keys = split_keys(v)?;
                clauses.push(Clause::Fixed(format!("key in ({})", keys.join(","))));
                continue;
            }
            "--linked-to" if service == "jira-read" && mode == "--find" && issue(v) => {
                clauses.push(Clause::Fixed(format!(
                    "issue in linkedIssues({})",
                    json!(v)
                )));
                continue;
            }
            "--order"
                if service == "jira-read"
                    && mode == "--find"
                    && matches!(v, "updated" | "created" | "priority" | "rank" | "key") =>
            {
                order = Some(v);
                continue;
            }
            "--name" if service == "jira-read" && mode == "--boards" => "name",
            "--project" if service == "jira-read" && mode == "--boards" => "projectKeyOrId",
            "--state" if service == "jira-read" && mode == "--sprints" => "state",
            _ => return Err(INVALID),
        };
        append_param(&mut route, param, &encode(v));
    }

    if service == "jira-read" && mode == "--find" && clauses.is_empty() {
        return Err(INVALID);
    }
    if service == "jira-read" && matches!(mode, "--backlog" | "--find") && !has_limit {
        append_param(&mut route, "maxResults", DEFAULT_LIMIT);
    }
    Ok(Parsed {
        service,
        mode,
        key: key_arg,
        route,
        clauses,
        order,
        related,
    })
}

pub(super) fn path(data: &Value, args: &[String]) -> Result<()> {
    parse(data, args).map(|_| ())
}

fn custom_fields(
    get: &mut impl FnMut(&str) -> Result<Value>,
) -> Result<BTreeMap<&'static str, String>> {
    let raw = get("rest/api/2/field")?;
    let list = raw.as_array().ok_or(RESPONSE)?;
    let mut by_schema: BTreeMap<&'static str, Vec<&str>> = BTreeMap::new();
    for item in list {
        let Some(obj) = item.as_object() else {
            return Err(RESPONSE);
        };
        let Some(schema) = obj
            .get("schema")
            .and_then(|s| s.get("custom"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some(kind) = [SPRINT_SCHEMA, EPIC_SCHEMA, RANK_SCHEMA, PARENT_LINK_SCHEMA]
            .into_iter()
            .find(|&k| k == schema)
        else {
            continue;
        };
        if let Some(id) = obj.get("id").and_then(Value::as_str) {
            by_schema.entry(kind).or_default().push(id);
        }
    }
    let mut resolved = BTreeMap::new();
    for (kind, ids) in by_schema {
        if ids.len() == 1
            && let Some(digits) = ids[0].strip_prefix("customfield_")
            && number(digits)
        {
            resolved.insert(kind, digits.to_owned());
        }
    }
    Ok(resolved)
}

fn board_filter(get: &mut impl FnMut(&str) -> Result<Value>, board: &str) -> Result<String> {
    let config = get(&format!("rest/agile/1.0/board/{board}/configuration"))?;
    let id = match config.get("filter").and_then(|f| f.get("id")) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err(SELECTOR),
    };
    number(&id).then_some(id).ok_or(SELECTOR)
}

fn add_neighbor(
    neighbors: &mut BTreeMap<String, Vec<String>>,
    key: Option<&str>,
    rel: String,
) -> Result<()> {
    let Some(k) = key.filter(|s| issue(s)) else {
        return Err(RESPONSE);
    };
    neighbors.entry(k.to_owned()).or_default().push(rel);
    Ok(())
}

fn fetch_related(
    key: &str,
    relations: &[&'static str],
    doc: &Value,
    get: &mut impl FnMut(&str) -> Result<Value>,
) -> Result<Value> {
    let Some(fields_obj) = doc.get("fields").and_then(Value::as_object) else {
        return Err(RESPONSE);
    };
    if doc["key"] != key {
        return Err(RESPONSE);
    }
    let needs_fields = relations
        .iter()
        .any(|r| matches!(*r, "parent" | "children"));
    let resolved = if needs_fields {
        custom_fields(get)?
    } else {
        BTreeMap::new()
    };
    let mut neighbors: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut searched = Vec::new();
    let mut not_searched = Vec::new();

    if relations.contains(&"links") {
        match fields_obj.get("issuelinks") {
            Some(Value::Array(links)) => {
                searched.push("links");
                for link in links {
                    let kind = link.get("type").and_then(Value::as_object);
                    for side in ["inward", "outward"] {
                        let field_name = format!("{side}Issue");
                        if let Some(other) = link.get(&field_name).and_then(Value::as_object) {
                            let label = kind
                                .and_then(|t| t.get(side))
                                .and_then(Value::as_str)
                                .map(|s| format!("{side}: {s}"))
                                .unwrap_or_else(|| side.into());
                            add_neighbor(
                                &mut neighbors,
                                other.get("key").and_then(Value::as_str),
                                label,
                            )?;
                        }
                    }
                }
            }
            None | Some(Value::Null) => not_searched.push("links"),
            Some(_) => return Err(RESPONSE),
        }
    }

    if relations.contains(&"parent") {
        searched.push("parent");
        if let Some(parent) = fields_obj.get("parent").and_then(Value::as_object) {
            add_neighbor(
                &mut neighbors,
                parent.get("key").and_then(Value::as_str),
                "parent".into(),
            )?;
        }
        for (schema, label) in [(EPIC_SCHEMA, "epic"), (PARENT_LINK_SCHEMA, "parent link")] {
            if let Some(cid) = resolved.get(schema)
                && let Some(value) = fields_obj.get(&format!("customfield_{cid}"))
            {
                searched.push(label);
                if !value.is_null() {
                    let extracted = value.as_str().or_else(|| {
                        value
                            .get("data")
                            .and_then(|d| d.get("key"))
                            .and_then(Value::as_str)
                    });
                    add_neighbor(&mut neighbors, extracted, label.into())?;
                }
            } else {
                not_searched.push(label);
            }
        }
    }

    if relations.contains(&"children") {
        let mut child_clauses = vec![format!("parent = {}", json!(key))];
        searched.push("subtasks");
        for (schema, label) in [
            (EPIC_SCHEMA, "epic children"),
            (PARENT_LINK_SCHEMA, "parent link children"),
        ] {
            if let Some(cid) = resolved.get(schema) {
                child_clauses.push(format!("cf[{cid}] = {}", json!(key)));
                searched.push(label);
            } else {
                not_searched.push(label);
            }
        }
        let jql = format!("{} ORDER BY key ASC", child_clauses.join(" OR "));
        let page = get(&format!(
            "rest/api/2/search?jql={}&maxResults={}&fields=parent",
            encode(&jql),
            MAX_KEYS + 1
        ))?;
        let Some(items) = page.get("issues").and_then(Value::as_array) else {
            return Err(RESPONSE);
        };
        if items.len() > MAX_KEYS
            || page
                .get("total")
                .and_then(Value::as_u64)
                .is_some_and(|t| t > MAX_KEYS as u64)
        {
            return Err(RELATED_LIMIT);
        }
        if page
            .get("total")
            .and_then(Value::as_u64)
            .is_some_and(|t| t != items.len() as u64)
        {
            return Err(RESPONSE);
        }
        for child in items {
            add_neighbor(
                &mut neighbors,
                child.get("key").and_then(Value::as_str),
                "child".into(),
            )?;
        }
    }

    neighbors.remove(key);
    if neighbors.len() > MAX_KEYS {
        return Err(RELATED_LIMIT);
    }
    let issues = if neighbors.is_empty() {
        Value::Array(vec![])
    } else {
        let keys = neighbors.keys().cloned().collect::<Vec<_>>().join(",");
        let batch = get(&format!(
            "rest/api/2/search?jql={}&maxResults={MAX_KEYS}",
            encode(&format!("key in ({keys})"))
        ))?;
        let Some(list) = batch.get("issues").and_then(Value::as_array) else {
            return Err(RESPONSE);
        };
        if list.len() > MAX_KEYS
            || batch
                .get("total")
                .and_then(Value::as_u64)
                .is_some_and(|t| t != list.len() as u64)
        {
            return Err(RESPONSE);
        }
        let mut returned = BTreeSet::new();
        for item in list {
            let Some(k) = item.get("key").and_then(Value::as_str) else {
                return Err(RESPONSE);
            };
            if !issue(k) || !neighbors.contains_key(k) || !returned.insert(k) {
                return Err(RESPONSE);
            }
        }
        batch["issues"].clone()
    };
    Ok(json!({
        "issues": issues,
        "relationships": neighbors,
        "relations_searched": searched,
        "not_searched": not_searched,
    }))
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
    let mut parsed = parse(data, args)?;
    identify(data, &mut get)?;

    if parsed.service == "jira-read" && parsed.mode == "--find" {
        let needs_fields = parsed.order == Some("rank")
            || parsed
                .clauses
                .iter()
                .any(|c| matches!(c, Clause::Sprint(_) | Clause::Epic(_)));
        let fields = if needs_fields {
            custom_fields(&mut get)?
        } else {
            BTreeMap::new()
        };
        let mut rendered = Vec::with_capacity(parsed.clauses.len());
        for clause in &parsed.clauses {
            let text = match clause {
                Clause::Fixed(s) => s.clone(),
                Clause::Sprint(v) => {
                    let id = fields.get(SPRINT_SCHEMA).ok_or(SELECTOR)?;
                    if *v == "open" {
                        format!("cf[{id}] in openSprints()")
                    } else {
                        format!("cf[{id}] = {v}")
                    }
                }
                Clause::Epic(k) => {
                    let id = fields.get(EPIC_SCHEMA).ok_or(SELECTOR)?;
                    format!("cf[{id}] = {}", json!(k))
                }
                Clause::Board(b) => {
                    let fid = board_filter(&mut get, b)?;
                    format!("filter = {fid}")
                }
            };
            rendered.push(text);
        }
        let mut jql = rendered.join(" AND ");
        if let Some(ord) = parsed.order {
            let ordering = match ord {
                "updated" => "updated DESC, key DESC".into(),
                "created" => "created DESC, key DESC".into(),
                "priority" => "priority DESC, key DESC".into(),
                "key" => "key ASC".into(),
                "rank" => {
                    let id = fields.get(RANK_SCHEMA).ok_or(SELECTOR)?;
                    format!("cf[{id}] ASC")
                }
                _ => return Err(INVALID),
            };
            jql.push_str(" ORDER BY ");
            jql.push_str(&ordering);
        }
        append_param(&mut parsed.route, "jql", &encode(&jql));
    }

    let doc = get(&parsed.route)?;
    let mut result = json!({"operation": &args[0][2..], "data": doc});
    if parsed.service == "asc-read" {
        result["has_more"] = result["data"]["links"]["next"].is_string().into();
        asc::relate(&mut result["data"], asc::include(parsed.mode))?;
    }
    if let (Some(key), Some(relations)) = (parsed.key, parsed.related.as_deref()) {
        let related = fetch_related(key, relations, &result["data"], &mut get)?;
        result["related"] = related;
    }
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
            "v1/builds?filter%5Bapp%5D=3&sort=-uploadedDate&include=preReleaseVersion,buildBetaDetail,betaBuildLocalizations&limit%5BbetaBuildLocalizations%5D=50",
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
