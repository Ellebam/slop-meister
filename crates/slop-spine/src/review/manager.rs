use super::{History, Pickup, Result, Session, Verdict, digest, now, pickup};
use serde_json::Value;
use slop_core::api::{process, validate};
use std::{process::Command, time::Duration};

fn manager(route: &str) -> Option<(&str, &str)> {
    let (host, name) = route
        .split_once(":bot:")
        .unwrap_or(("local", route.strip_prefix("bot:").unwrap_or("")));
    (validate::is_slug(host, 64) && validate::is_ident(name, 64)).then_some((host, name))
}

fn chats(route: &str) -> Result<Value> {
    let (host, name) = manager(route).ok_or("invalid manager bot")?;
    // A worker can set a sender label. Read the bot's own output on its pinned host.
    let binary = if cfg!(target_os = "macos") {
        "/Applications/Orca.app/Contents/Resources/bin/orca"
    } else {
        "/usr/bin/orca-ide"
    };
    let mut cmd = Command::new(binary);
    cmd.env_remove("ORCA_PAIRING_CODE").args([
        "bot",
        "chats",
        "--environment",
        host,
        "--bot",
        name,
        "--json",
    ]);
    let out = process::run(&mut cmd, Duration::from_secs(15), 1024 * 1024)
        .map_err(|_| "cannot read manager chats")?;
    let data: Value =
        serde_json::from_slice(&out.stdout).map_err(|_| "invalid manager response")?;
    if out.code != 0
        || data["ok"] != true
        || data["result"]["bot"] != name
        || data["result"]["truncated"] == true
    {
        return Err("manager bot not confirmed".into());
    }
    Ok(data)
}

fn confirmed(data: &Value, chat: &str, expected: &str, after: i64) -> bool {
    data["result"]["chats"].as_array().is_some_and(|rows| {
        rows.iter().any(|r| {
            r["id"] == chat
                && r["closed"] == false
                && r["lastSaid"] == expected
                && r["lastActivityAt"]
                    .as_i64()
                    .is_some_and(|ms| ms / 1000 >= after && pickup::fresh(ms / 1000, now()))
        })
    })
}

pub(super) fn challenge(s: &Session, grant: &Pickup) -> Result<Option<(String, String)>> {
    let state: Value = s.load("state.json")?;
    let Some(route) = state["manager_run"]
        .as_str()
        .filter(|v| manager(v).is_some())
    else {
        return Ok(None);
    };
    let id = digest(format!("{route}:{}", grant.target));
    Ok(Some((
        route.into(),
        format!("Approve {} round {} {id}", grant.mode, grant.round),
    )))
}

pub(super) fn approve(
    s: &Session,
    h: &mut History,
    old: &Verdict,
    next: u32,
    chat: Option<&str>,
) -> Result<()> {
    let grant =
        pickup::target(s, h, old, next, false).map_err(|e| format!("round limit reached: {e}"))?;
    let (route, expected) = challenge(s, &grant)?.ok_or(
        "round limit reached, no manager, use --board-answer after generating a question with --status",
    )?;
    let id = grant.target.clone();
    let chat = chat.ok_or_else(|| format!(
        "round limit reached, use --status for a board question or --manager-answer <chat-id> for the manager reply: {expected}"
    ))?;
    if !validate::is_ident(chat, 128)
        || h.exceptions.contains_key(&id)
        || !confirmed(&chats(&route)?, chat, &expected, old.at)
    {
        return Err("manager approval missing, used or stale".into());
    }
    h.exceptions.insert(id, grant);
    Ok(())
}

#[test]
fn only_the_exact_recent_bot_reply_counts() {
    use serde_json::json;
    let t = now();
    let expected = "Approve diff round 3 abc";
    let mut data = json!({"result":{"messages":[{"from_handle":"bot:Lead","body":expected}]}});
    assert!(!confirmed(&data, "chat", expected, t));
    data["result"]["chats"] =
        json!([{"id":"chat","closed":false,"lastSaid":expected,"lastActivityAt":t*1000}]);
    assert!(confirmed(&data, "chat", expected, t));
    assert!(!confirmed(&data, "other", expected, t));
    assert!(!confirmed(&data, "chat", "Approve end round 3 abc", t));
    assert!(!confirmed(&data, "chat", "Approve diff round 4 abc", t));
    assert!(!confirmed(&data, "chat", expected, t + 1));
}
