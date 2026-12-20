use super::{Client, Result, TEXT, arg, print, transport};
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_spine::review::PendingPickup;
use std::path::Path;

fn expected(name: &str) -> Result<Value> {
    let path = std::path::absolute(name).map_err(|_| "invalid expect path")?;
    let bytes = transport::read(&path, TEXT, true)?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| "invalid expect file")?;
    if v.is_object()
        || v.as_array()
            .is_some_and(|a| a.iter().all(|v| v.is_null() || v.is_object()))
    {
        Ok(v)
    } else {
        Err("expected an action or list of actions")
    }
}

fn verify(action: &Value, want: &Value) -> Result<()> {
    let bad = "the pressed action differs from the fresh read";
    if !want.is_object()
        || !want["kind"].is_string()
        || !want["target"].is_object()
        || action["kind"] != want["kind"]
        || action["target"] != want["target"]
        || action["text"] != *want.get("text").unwrap_or(&json!(""))
        || want.get("command").is_some_and(|s| s != &action["command"])
    {
        return Err(bad);
    }
    if let Some(name) = action["target"].get("body_file") {
        let path = Path::new(name.as_str().ok_or(bad)?);
        if !path.is_absolute() {
            return Err(bad);
        }
        let text = action["text"].as_str().ok_or(bad)?;
        if text.chars().count() > 4000 || transport::read(path, 16000, true)? != text.as_bytes() {
            return Err("the body file differs from the approved text");
        }
    }
    Ok(())
}

fn actions(q: &Value, want: &Value) -> Result<(u8, Value)> {
    let answer = &q["answer"];
    let mut result = json!({"number":q["number"],"note":answer["note"]});
    if q["approve_all"] != true {
        let a = &answer["matched"];
        let valid = verify(a, want).is_ok();
        result["approved"] = if valid { a.clone() } else { Value::Null };
        return Ok((u8::from(!valid), result));
    }
    let mut approved = Vec::new();
    let mut refused = answer["refused"].as_array().cloned().unwrap_or_default();
    for a in answer["matched"].as_array().into_iter().flatten() {
        let pos = a["action"]
            .as_u64()
            .and_then(|n| n.checked_sub(1))
            .ok_or("invalid action position")?;
        match verify(a, &want[pos as usize]) {
            Ok(()) => approved.push(a),
            Err(e) => refused.push(json!({"action":a["action"],"reason":e})),
        }
    }
    refused.sort_by_key(|v| v["action"].as_u64());
    result["approved"] = json!(approved);
    result["refused"] = refused.into();
    Ok((u8::from(approved.is_empty()), result))
}

pub(super) fn pickup(m: &ArgMatches, client: &Client, n: u64) -> Result<u8> {
    let once = m.get_flag("once");
    let mut req = json!({"number":n,"op":if once{"take"}else{"read"}});
    if let Some(file) = arg(m, "expect") {
        if !once {
            return Err("--expect needs --once");
        }
        req["expect"] = expected(file)?;
    }
    let expect = req.get("expect").is_some();
    let cwd = std::env::current_dir().map_err(|_| "missing workspace")?;
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists());
    let pinned = !expect
        && client.run.starts_with("run_")
        && root
            .and_then(|ws| crate::workspace::location(ws).ok())
            .is_some_and(|dir| dir.join("spine.lock.toml").exists());
    let preflight = once && pinned;
    let q = if preflight {
        client.ask(json!({"op":"read","number":n}))?
    } else {
        client.ask(req.clone())?
    };
    if q["answer"].is_null() {
        return Err("no answer yet");
    }
    if q["state"] != "answered" || !q["answer"].is_object() {
        return Err("invalid board answer");
    }
    let action = q.get("actions").is_some() || q["answer"]["type"] == "action" || expect;
    let extra = !action && q["answer"]["option"] == "One more review round";
    let waiver = !action && q["answer"]["option"] == "Waive this diff review";
    if waiver && (!pinned || q["answer"]["note"] != "" || client.endpoint.name() != "remote") {
        return Err("diff waiver needs a verified remote answer without a note");
    }
    if pinned && (extra || waiver) && q["answer"]["note"] == "" {
        if !once {
            return Err("review pickup requires --once from the workspace root");
        }
        if root != Some(cwd.as_path()) {
            return Err("pick up the review answer from the workspace root");
        }
        if q["answer"]["choice"] != 1
            || q["options"][0] != q["answer"]["option"]
            || (extra && q["options"][1] != "Abandon this attempt and restart the task")
            || q["answer"].get("type").is_some()
            || !matches!(
                (&client.endpoint, q["answer"]["source"].as_str()),
                (transport::Endpoint::Local, Some("local"))
                    | (
                        transport::Endpoint::Remote(..) | transport::Endpoint::Socket(_),
                        Some("mac" | "phone")
                    )
            )
            || arg(m, "config").is_some()
        {
            return Err("invalid extra review answer");
        }
        let environment = match &client.endpoint {
            transport::Endpoint::Remote(_, own) => {
                if client.environment.is_some_and(|env| env != own) {
                    return Err("foreign board environment");
                }
                "local"
            }
            _ => client
                .environment
                .filter(|e| !e.is_empty())
                .unwrap_or("local"),
        };
        let grant = PendingPickup::prepare(&q, client.run, environment)?;
        // Older boards reject expect on non-actions without consuming the answer.
        req["expect"] = json!({"review":q});
        let taken = client.ask(req.clone()).map_err(
            |_| "review take unconfirmed, retry the same pickup on a board supporting recovery",
        )?;
        let at = taken["answer"]["taken_at"]
            .as_i64()
            .ok_or("missing first take time")?;
        let mut expected = q;
        if expected["answer"].get("taken_at").is_none() {
            expected["answer"]["taken_at"] = at.into();
        }
        if taken != expected {
            return Err("board answer changed during pickup");
        }
        let next = grant.save(at)?;
        req["expect"] = json!({"review_ack":taken});
        let ack = client.ask(req).is_ok_and(|v| v == taken);
        let mut result = taken;
        result["next"] = next.into();
        result["acknowledged"] = ack.into();
        if !ack {
            eprintln!(
                "board: receipt saved, acknowledgement uncertain. Retry the same pickup if still listed."
            );
        }
        print(m.get_flag("json"), 0, &result)?;
        return Ok(0);
    }
    if extra {
        eprintln!("board: no review grant for a note or outside the owning worker session");
    }
    if preflight {
        let taken = client.ask(req.clone())?;
        if taken != q {
            return Err("board answer changed during pickup");
        }
    }
    let (code, result) = if action {
        actions(&q, &req["expect"])?
    } else {
        (0, q)
    };
    let json = m.get_flag("json");
    print(json, code, &result)?;
    if !once && !action && client.ask(json!({"op":"remove","number":n})).is_err() {
        eprintln!("board: answer printed but removal was not confirmed");
        return Ok(1);
    }
    Ok(code)
}

#[test]
fn action_requires_unchanged_target_and_body() {
    let dir = tempfile::tempdir().unwrap();
    let body = dir.path().canonicalize().unwrap().join("body");
    std::fs::write(&body, "exact\r\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&body, std::fs::Permissions::from_mode(0o600)).unwrap();
    let a = json!({"kind":"pr-comment","target":{"body_file":body},"text":"exact\r\n"});
    assert!(verify(&a, &a).is_ok());
    let mut changed = a.clone();
    changed["target"]["other"] = true.into();
    assert!(verify(&a, &changed).is_err());
    std::fs::write(&body, "exact\n").unwrap();
    assert_eq!(
        verify(&a, &a),
        Err("the body file differs from the approved text")
    );
}
