use super::{Client, Result, TEXT, arg, print, takeover, transport};
use clap::ArgMatches;
use serde_json::{Value, json};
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
        if let Err(reason) = verify(a, want) {
            let reason = if a.is_null() {
                answer["reason"]
                    .as_str()
                    .unwrap_or("the board matched no action")
            } else {
                reason
            };
            result["approved"] = Value::Null;
            result["reason"] = reason.into();
            return Ok((1, result));
        }
        result["approved"] = a.clone();
        return Ok((0, result));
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
    if let Some(reason) = answer["reason"].as_str() {
        result["reason"] = reason.into();
    }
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
    if client.run.starts_with("bot:")
        && client.ask(json!({"op":"list"}))?["questions"]
            .as_array()
            .is_some_and(|all| all.iter().any(|q| q["number"] == n && takeover::held(q)))
    {
        return Err("this answer belongs to a take-over, repeat ikarus launch with --take-over");
    }
    let q = client.ask(req.clone())?;
    if q["answer"].is_null() {
        return Err("no answer yet");
    }
    if q["state"] != "answered" || !q["answer"].is_object() {
        return Err("invalid board answer");
    }
    let action = q.get("actions").is_some() || q["answer"]["type"] == "action" || expect;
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
