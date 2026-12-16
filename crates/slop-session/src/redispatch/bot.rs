use crate::{clients::orca, meter::identity};
use serde_json::{Value, json};
use slop_core::api::lock::Lock;
use std::path::Path;
fn one<'a>(mut items: impl Iterator<Item = &'a Value>) -> Result<&'a Value, String> {
    let item = items.next().ok_or("missing bot evidence")?;
    if items.next().is_some() {
        return Err("ambiguous bot evidence".into());
    }
    Ok(item)
}
fn rows<'a>(data: &'a Value, key: &str) -> Result<&'a [Value], String> {
    data[key]
        .as_array()
        .filter(|a| a.iter().all(Value::is_object))
        .map(Vec::as_slice)
        .ok_or("unknown bot observation".into())
}
pub(super) fn decide(ws: &Path, clear: bool) -> Result<Value, String> {
    if std::env::current_dir().ok().as_deref() != Some(ws)
        || ws.parent() != Some(&identity::home()?.join(".orca/bots"))
    {
        return Err("foreign bot".into());
    }
    let bots = orca(&["bot", "list", "--environment", "local"])?;
    let listing = orca(&["bot", "chats", "--all", "--environment", "local"])?;
    let chats = rows(&listing, "chats")?;
    let chat = one(chats.iter().filter(|c| c["self"] == true))?;
    let id = chat["id"]
        .as_str()
        .filter(|s| !s.is_empty() && chat["home"] == true)
        .ok_or("not home chat")?;
    let bot = one(rows(&bots, "bots")?
        .iter()
        .filter(|b| b.get("server").is_none() && b["name"] == listing["bot"]))?;
    let key = bot["id"].as_str().ok_or("no bot id")?;
    crate::launch::watch::owner(&format!("bot:{key}"))?;
    let count = match bot["agent"].as_str() {
        Some("claude") => identity::count(
            ws,
            "claude",
            &std::env::var("CLAUDE_CODE_SESSION_ID").map_err(|_| "missing chat session")?,
        )?,
        Some("antigravity") if chats.iter().filter(|c| c["closed"] != true).count() == 1 => {
            let db = identity::home()?.join(".gemini/antigravity-cli/conversation_summaries.db");
            let bindings =
                slop_transcripts::reader::agy_bindings(&db).map_err(|_| "unknown bot store")?;
            let active = bindings
                .iter()
                .rev()
                .find(|r| !r.child && r.workspaces.iter().any(|s| Path::new(s) == ws))
                .ok_or("unknown conversation")?;
            identity::count(ws, "agy", &active.id)?
        }
        _ => return Err("unsupported bot".into()),
    };
    let outcome = |action: &str| Ok(json!({"action":action,"compactions":count}));
    if count <= 20 {
        return outcome("continue");
    }
    if !clear {
        return outcome("protected");
    }
    let _guard =
        Lock::acquire(&ws.join(".slopmeister-tmp/reset.lock")).map_err(|_| "reset busy")?;
    let listing = orca(&["automations", "list", "--environment", "local"])?;
    let reset = one(rows(&listing, "automations")?.iter().filter(|a| {
        a["bot"]["botId"] == key
            && a["name"]
                .as_str()
                .is_some_and(|s| s.starts_with("Nightly soft reset"))
    }))?;
    let reset = reset["id"]
        .as_str()
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .ok_or("missing reset")?;
    let runs = orca(&[
        "automations",
        "runs",
        "--id",
        reset,
        "--limit",
        "20",
        "--environment",
        "local",
    ])?;
    if rows(&runs, "runs")?
        .iter()
        .any(|row| match row["status"].as_str() {
            Some("completed") => row["chatSessionId"] == id,
            Some(
                "dispatch_failed"
                | "skipped_precheck"
                | "skipped_missed"
                | "skipped_unavailable"
                | "skipped_needs_interactive_auth",
            ) => false,
            _ => true,
        })
    {
        return outcome("already-reset");
    }
    orca(&[
        "automations",
        "run",
        "--id",
        reset,
        "--environment",
        "local",
    ])?;
    outcome("reset")
}
