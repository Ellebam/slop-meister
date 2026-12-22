use super::{Result, field, post::text};
use regex::Regex;
use serde_json::{Value, json};
use slop_core::api::{hex, validate};
use std::sync::LazyLock;

static BRANCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9._/-]{0,199}\z").unwrap());
static REPOSITORY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[a-z0-9][a-z0-9.-]{0,252}(?::[0-9]{1,5})?(?:/[A-Za-z0-9_.-]{1,100}){2,20}\z")
        .unwrap()
});
static REMOTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(?:(?:https://|ssh://[A-Za-z0-9._-]{1,64}@)[a-z0-9.-]{1,253}(?::[0-9]{1,5})?/[A-Za-z0-9._~/-]{1,400}|[A-Za-z0-9._-]{1,64}@[a-z0-9.-]{1,253}:[A-Za-z0-9._~/-]{1,400})\z").unwrap()
});
static UPDATED_AT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{1,9})?Z\z")
        .unwrap()
});

static IMAGE_ROUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A/api/image/[1-9][0-9]{0,8}/[1-9]\z").unwrap());
static ACTION_ROUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A/api/(?:answer|remove)/[1-9][0-9]{0,8}\z").unwrap());

pub(crate) fn valid(s: &str, pattern: &str) -> bool {
    match pattern {
        "/api/image/[1-9][0-9]{0,8}/[1-9]" => IMAGE_ROUTE.is_match(s),
        "/api/(answer|remove)/[1-9][0-9]{0,8}" => ACTION_ROUTE.is_match(s),
        "term_[A-Za-z0-9_-]{1,128}" => s
            .strip_prefix("term_")
            .is_some_and(|t| validate::is_word(t, 128)),
        "msg_[A-Za-z0-9_-]{1,128}" => s
            .strip_prefix("msg_")
            .is_some_and(|m| validate::is_word(m, 128)),
        _ => unreachable!("unexpected board validation pattern: {pattern}"),
    }
}
pub(crate) fn owner(run: &str, env: &str) -> Result<()> {
    let valid_run = run
        .strip_prefix("run_")
        .is_some_and(|s| (6..=40).contains(&s.len()) && hex::is_lower_hex(s, s.len()))
        || validate::is_bot(run);
    if !valid_run || (!env.is_empty() && !validate::is_slug(env, 32)) {
        return Err("invalid owner".into());
    }
    Ok(())
}

// Match Python splitlines() for both single-line fields and GitLab quick actions.
const BREAKS: [char; 10] = [
    '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
];

fn line(s: &str, limit: usize) -> bool {
    text(s, limit, true).is_ok_and(|v| v == s) && !s.contains(BREAKS)
}
fn target(key: &str, value: &Value) -> bool {
    if key == "pull_request" {
        return value
            .as_u64()
            .is_some_and(|n| (1..=1_000_000_000).contains(&n));
    }
    if key == "used" {
        return value.as_u64().is_some_and(|n| (1..=1000).contains(&n));
    }
    let Some(s) = value.as_str() else {
        return false;
    };
    match key {
        "task" => validate::is_ident(s, 128),
        "stage" => matches!(s, "plan" | "diff" | "end"),
        "head" | "base" | "tree" => validate::is_git_sha(s),
        "branch" => {
            BRANCH.is_match(s)
                && !s.contains("..")
                && !s.contains("//")
                && !s.ends_with(".lock")
                && !s.ends_with(['.', '/'])
        }
        "directory" | "body_file" => {
            s.starts_with('/')
                && s.len() <= 1024
                && !s.chars().any(char::is_control)
                && !s[1..].split('/').any(|p| matches!(p, "" | "." | ".."))
        }
        "forge" => matches!(s, "github" | "gitlab"),
        "repository" => REPOSITORY.is_match(s) && !s.split('/').any(|x| matches!(x, "." | "..")),
        "remote" => REMOTE.is_match(s),
        "updated_at" => UPDATED_AT.is_match(s),
        "title" => line(s, 256),
        _ => false,
    }
}

fn quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
    {
        s.into()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

fn display(kind: &str, t: &Value, body: &str) -> Result<String> {
    let get = |k| field(t, k);
    if kind == "commit" {
        return Ok(format!(
            "git -C {} commit --message {}",
            quote(get("directory")?),
            quote(body)
        ));
    }
    if kind == "push" {
        let dir = get("directory")?;
        return Ok(format!("slop deliver --push-only --cwd {}", quote(dir)));
    }
    if kind == "review" {
        return Ok(format!("slop review run --mode {}", get("stage")?));
    }
    let repo = get("repository")?;
    let n = &t["pull_request"];
    let command = match (get("forge")?, kind) {
        ("github", "merge") => format!(
            "gh pr merge {n} --repo {repo} --merge --match-head-commit {}",
            get("head")?
        ),
        ("github", "pr-update") => format!(
            "gh pr edit {n} --repo {repo} --title {} --body-file {}",
            quote(get("title")?),
            quote(get("body_file")?)
        ),
        ("github", _) => format!(
            "gh pr comment {n} --repo {repo} --body-file {}",
            quote(get("body_file")?)
        ),
        (_, "merge") => format!(
            "glab mr merge {n} --repo https://{repo} --sha {} --auto-merge=false --yes",
            get("head")?
        ),
        (_, "pr-update") => format!(
            "glab mr update {n} --repo https://{repo} --title {} --description-file {} --yes",
            quote(get("title")?),
            quote(get("body_file")?)
        ),
        _ => format!(
            "glab mr note create {n} --repo https://{repo} --message {}",
            quote(body)
        ),
    };
    Ok(command)
}

pub(super) fn normalize(a: Value) -> Result<Value> {
    let kind = field(&a, "kind")?;
    if a.as_object()
        .unwrap()
        .keys()
        .any(|k| !matches!(k.as_str(), "target" | "text" | "kind"))
    {
        return Err("extra field".into());
    }
    let keys = match kind {
        "commit" => "directory branch head tree",
        "push" => "directory remote branch head",
        "merge" => "forge repository pull_request branch head base",
        "pr-update" => "forge repository pull_request updated_at title body_file",
        "pr-comment" => "forge repository pull_request body_file",
        "review" => "task stage used",
        _ => return Err("unknown action".into()),
    };
    let t = &a["target"];
    if t.as_object().ok_or("target")?.len() != keys.split_whitespace().count()
        || !keys.split_whitespace().all(|k| target(k, &t[k]))
        || (t["forge"] == "github" && field(t, "repository")?.matches('/').count() != 2)
    {
        return Err("invalid target".into());
    }
    let body = match a.get("text") {
        None => "",
        Some(v) => v.as_str().ok_or("text")?,
    };
    text(body, 4000, kind == "pr-comment")?;
    if (kind == "commit" && !line(body, 4000))
        || (matches!(kind, "merge" | "push" | "review") && !body.is_empty())
        || (t["forge"] == "gitlab" && body.split(BREAKS).any(|s| s.trim_start().starts_with('/')))
    {
        return Err("invalid action text".into());
    }
    Ok(json!({"kind":kind,"target":t,"text":body,"command":display(kind,t,body)?}))
}

/// Every process of the user reaches a local board, so its press proves nothing for these.
pub(super) fn operator_only(action: &Value) -> bool {
    action["kind"] == "merge" || action["kind"] == "review"
}

pub(super) fn checked(q: &Value, a: Value, take: bool, expect: Option<&Value>) -> Result<Value> {
    let all = q["approve_all"] == true;
    let list = q["actions"].as_array();
    if let Some(e) = expect {
        let n = list.ok_or("not an action")?.len();
        if if all {
            !e.as_array()
                .is_some_and(|v| v.len() == n && v.iter().all(|x| x.is_null() || x.is_object()))
        } else {
            !e.is_object()
        } {
            return Err("bad expectation".into());
        }
    } else if all && take {
        return Err("missing expectations".into());
    }
    if a["type"] != "action" {
        return Ok(a);
    }
    let mut result = json!({"type":"action","note":a["note"],"matched":null});
    if all {
        result["matched"] = json!([]);
        result["refused"] = json!([])
    }
    let Some(e) = expect.filter(|_| take) else {
        result["reason"] = json!("an action answer approves only through pickup --once --expect");
        return Ok(result);
    };
    let Some(source @ ("mac" | "phone" | "local")) = a["source"].as_str() else {
        result["reason"] = json!("the answer has no verified phone, Mac or local source");
        return Ok(result);
    };
    if a["value"].is_null() && a["all"] != true {
        result["reason"] = json!("no action button was pressed");
        return Ok(result);
    }
    if a["all"] == true && !all {
        return Err("unexpected batch".into());
    }
    let list = list.ok_or("actions")?;
    let mut found = false;
    for (i, item) in list.iter().enumerate() {
        if a["all"] != true && a["value"] != i + 1 {
            continue;
        }
        let entry = if all { &e[i] } else { e };
        found = true;
        let refusal = if source == "local" && operator_only(item) {
            Some("This button counts only from the operator's phone or Mac.")
        } else if entry.is_null() {
            Some("the pressed action has no fresh read")
        } else if entry["kind"] != item["kind"]
            || entry["target"] != item["target"]
            || entry.get("text").unwrap_or(&json!("")) != &item["text"]
        {
            Some("the pressed action differs from the fresh read")
        } else {
            None
        };
        if let Some(reason) = refusal {
            if all {
                result["refused"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"action":i+1, "reason":reason}));
            } else {
                result["reason"] = json!(reason);
            }
        } else if all {
            let mut action = item.clone();
            action["action"] = json!(i + 1);
            result["matched"].as_array_mut().unwrap().push(action);
        } else {
            result["matched"] = item.clone()
        }
    }
    if !found {
        return Err("no action".into());
    }
    Ok(result)
}

#[test]
fn push_quotes_the_workspace_and_requires_the_displayed_head() {
    let mut fresh = json!({"kind":"push","target":{"directory":"/work/task one",
        "branch":"task","remote":"https://example.org/team/project","head":"a".repeat(40)}});
    let action = normalize(fresh.clone()).unwrap();
    assert_eq!(
        action["command"],
        "slop deliver --push-only --cwd '/work/task one'"
    );
    let question = json!({"actions":[action]});
    let answer = json!({"type":"action","source":"phone","value":1});
    let pickup = |target: &Value| checked(&question, answer.clone(), true, Some(target)).unwrap();
    assert_eq!(pickup(&fresh)["matched"], action);
    fresh["target"]["head"] = json!("b".repeat(40));
    let stale = pickup(&fresh);
    assert!(stale["matched"].is_null());
    assert_eq!(
        stale["reason"],
        "the pressed action differs from the fresh read"
    );
}
