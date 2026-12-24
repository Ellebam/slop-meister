#[test]
fn joining_preserves_peer_and_nudge_and_refuses_owner_change() {
    let temp = tempfile::tempdir().unwrap();
    let bot = temp.path().canonicalize().unwrap();
    let dir = bot.join(".slopmeister-tmp/worker-watch");
    let owner = json!({"workspace":bot,"run":"bot:sample","handle":"chat"});
    let mut member = json!({"host":"local","workspace":"/worker","session":"12345678-0000-0000-0000-000000000001","since":4,"nudged":3});
    join(&dir, &owner, &member).unwrap();
    let first = member.clone();
    member["workspace"] = json!("/second");
    join(&dir, &owner, &member).unwrap();
    member["since"] = json!(7);
    member["nudged"] = json!(0);
    join(&dir, &owner, &member).unwrap();
    let path = dir.join("roster.json");
    let data: Value = state::load(&path).unwrap();
    assert_eq!(data["workers"][0], first);
    assert_eq!(data["workers"][1]["since"], 4);
    assert_eq!(data["workers"][1]["nudged"], 3);
    assert_eq!(data["workers"].as_array().unwrap().len(), 2);
    let mut foreign = owner.clone();
    foreign["handle"] = json!("foreign");
    assert!(join(&dir, &foreign, &member).is_err());
    let _guard = Lock::acquire(&dir.join("control")).unwrap();
    assert!(join(&dir, &owner, &first).is_err());
    assert_eq!(state::load::<Value>(&path).unwrap(), data);
}

use crate::{clients::orca, workspace::private};
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state, validate};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
};

pub fn owner(run: &str) -> Result<Value, String> {
    verified_owner(run, false)
}

/// The bot whose chat this is, for a command that names another bot.
pub(crate) fn caller() -> Result<Value, String> {
    let chats = orca(&["bot", "chats", "--environment", "local", "--all"])?;
    owner(&format!(
        "bot:{}",
        chats["bot"].as_str().ok_or("unknown calling bot")?
    ))
}

/// `route` as this host sees it.
pub(crate) fn local_form<'a>(route: &'a str, own: &str) -> &'a str {
    route
        .strip_prefix(own)
        .and_then(|r| r.strip_prefix(':'))
        .filter(|r| r.starts_with("bot:"))
        .unwrap_or(route)
}

pub(crate) fn registered(route: &str) -> Result<(), String> {
    let refused = || format!("{route} is not a registered bot. Nothing was changed.");
    let Ok((host, bot, true)) = crate::mail::route(route) else {
        return Err(refused());
    };
    let name = bot.trim_start_matches("bot:");
    let list = orca(&["bot", "list", "--environment", "local"])?;
    let found = list["bots"].as_array().is_some_and(|rows| {
        rows.iter().any(|b| {
            b["name"] == name
                && match host {
                    Some(host) => b["server"]["on"] == host,
                    None => b.get("server").is_none(),
                }
        })
    });
    if found { Ok(()) } else { Err(refused()) }
}

/// Refuses unless the computer of the saved manager answers nothing, as far as this host can see.
pub(crate) fn gone(saved: &str) -> Result<(), String> {
    let keeps = |why: String| {
        Err(format!(
            "manager mismatch: only {saved} can do this. It is not gone: {why}. Nothing was changed."
        ))
    };
    let Ok((Some(host), bot, true)) = crate::mail::route(saved) else {
        return keeps("it works on this host".into());
    };
    let status = ["status", "--environment", host];
    match crate::clients::orca_raw(&status, std::time::Duration::from_secs(30)) {
        Ok(_) => return keeps(format!("{host} answers")),
        Err(e) => match e.code() {
            "timeout" | "runtime_timeout" | "remote_runtime_unavailable" => (),
            code => return keeps(format!("Orca cannot tell if {host} answers ({code})")),
        },
    }
    // The other direction: a paired computer that is connected to this host right now.
    let name = bot.trim_start_matches("bot:");
    let list = orca(&["bot", "list", "--environment", "local"])?;
    let clients = list["clients"].to_string();
    if !list["clients"].is_array()
        || clients.contains(&json!(name).to_string())
        || clients.contains("\"moreBots\":true")
    {
        return keeps("its computer is connected to this one or Orca cannot tell".into());
    }
    Ok(())
}

fn verified_owner(run: &str, takeover: bool) -> Result<Value, String> {
    let selector = run
        .strip_prefix("bot:")
        .filter(|s| validate::is_ident(s, 64))
        .ok_or("manager requires a local bot")?;
    let handle = std::env::var("ORCA_AGENT_SESSION_ID").map_err(|_| "missing manager chat")?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let bots = Path::new(&std::env::var_os("HOME").ok_or("missing HOME")?).join(".orca/bots");
    let record = cwd.join("bot.json");
    if !validate::is_word(&handle, 128)
        || cwd.parent() != Some(&bots)
        || !record.symlink_metadata().is_ok_and(|m| {
            m.is_file() && m.uid() == rustix::process::getuid().as_raw() && m.len() <= 65536
        })
    {
        return Err("unverified manager workspace or chat".into());
    }
    let bot: Value = serde_json::from_slice(&fs::read(record).map_err(|_| "missing bot record")?)
        .map_err(|_| "invalid bot record")?;
    let list = orca(&["bot", "list", "--environment", "local"])?;
    let mut matched = None;
    for row in list["bots"].as_array().ok_or("missing bot list")? {
        if row.get("server").is_some() {
            continue;
        }
        let id = row["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing bot id")?;
        let name = row["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing bot name")?;
        if (selector == id || selector == name)
            && (matched.replace(name).is_some() || bot["id"] != id)
        {
            return Err("ambiguous or foreign manager".into());
        }
    }
    let chats = orca(&["bot", "chats", "--environment", "local", "--all"])?;
    let rows = chats["chats"].as_array().ok_or("missing chat list")?;
    if chats["bot"] != matched.ok_or("manager not listed")?
        || rows
            .iter()
            .any(|r| !r.is_object() || r.get("self").is_some_and(|v| !v.is_boolean()))
        || rows.iter().filter(|r| r["self"] == true).count() != 1
    {
        return Err("manager chat not verified".into());
    }
    if takeover
        && !rows.iter().any(|r| {
            r["self"] == true && r["home"] == true && r["closed"] != true && r["id"] == handle
        })
    {
        return Err("different watch owner".into());
    }
    Ok(json!({"workspace":cwd,"handle":handle,"run":run}))
}

// Only a fresh Home Chat observation under the control lock may move the lease.
pub(crate) fn rebind(previous: &Value, current: &Value) -> Result<(), String> {
    let run = current["run"].as_str().ok_or("missing manager")?;
    if previous["workspace"] != current["workspace"]
        || previous["run"] != run
        || !previous["handle"]
            .as_str()
            .is_some_and(|s| validate::is_word(s, 128))
        || verified_owner(run, true).as_ref() != Ok(current)
    {
        return Err("different watch owner".into());
    }
    Ok(())
}

pub fn join(directory: &Path, owner: &Value, member: &Value) -> Result<(), String> {
    let root = Path::new(owner["workspace"].as_str().ok_or("missing manager path")?);
    if directory != root.join(".slopmeister-tmp/worker-watch")
        || root.canonicalize().ok().as_deref() != Some(root)
        || directory.parent().unwrap().is_symlink()
    {
        return Err("unsafe watch directory".into());
    }
    let host = member["host"].as_str().ok_or("missing worker host")?;
    let ws = member["workspace"]
        .as_str()
        .ok_or("missing worker workspace")?;
    if !crate::plots::name(host)
        || host.len() > 64
        || !ws.starts_with('/')
        || ws.len() > 4096
        || ws.chars().any(char::is_control)
        || ws[1..].split('/').any(|s| matches!(s, "" | "." | ".."))
        || !member["session"]
            .as_str()
            .is_some_and(|s| s.is_empty() || validate::is_uuid_lower(s))
        || !member["nudged"].is_u64()
        || !member["since"].is_u64()
    {
        return Err("invalid worker identity".into());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .map_err(|e| e.to_string())?;
    private(directory)?;
    let _guard =
        Lock::acquire(&directory.join("control")).map_err(|_| "watch control busy or unsafe")?;
    let path = directory.join("roster.json");
    let mut roster: Value = match state::load(&path) {
        Ok(row) => row,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => {
            json!({"owner":owner,"workers":[]})
        }
        Err(_) => return Err("unreadable watch roster".into()),
    };
    let changed = roster["owner"] != *owner;
    if changed {
        rebind(&roster["owner"], owner)?;
        roster["owner"] = owner.clone();
    }
    let workers = roster["workers"].as_array_mut().ok_or("invalid roster")?;
    let mut existing = None;
    for (i, row) in workers.iter().enumerate() {
        if !row["workspace"].is_string()
            || !row["host"].is_string()
            || !row["session"].is_string()
            || !row["since"].is_u64()
            || !row["nudged"].is_u64()
        {
            return Err("invalid watch row".into());
        }
        if row["workspace"] == ws && row["host"] == host && existing.replace(i).is_some() {
            return Err("duplicate worker".into());
        }
    }
    match existing {
        Some(i) if workers[i]["session"] == member["session"] => {
            if !changed {
                return Ok(());
            }
        }
        Some(i) => workers[i] = member.clone(),
        None if workers.len() < 100 => workers.push(member.clone()),
        None => return Err("worker limit reached".into()),
    }
    state::save(&path, &roster).map_err(|_| "failed to save watch roster".into())
}

pub fn enroll(owner: &Value, host: &str, workspace: &Path, session: &str) -> Result<(), String> {
    let root = Path::new(
        owner["workspace"]
            .as_str()
            .ok_or("missing manager workspace")?,
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "clock unavailable")?
        .as_millis();
    join(
        &root.join(".slopmeister-tmp/worker-watch"),
        owner,
        &json!({"host":host,"workspace":workspace,"session":session,"nudged":0,"since":now}),
    )?;
    let status = crate::worker::ensure()?;
    if !matches!(status["watch"].as_str(), Some("alive" | "restarted")) {
        return Err("watch not active".into());
    }
    Ok(())
}

/// A transfer that was not confirmed can leave a running worker that names its new manager.
/// The old one watches that session until the new one confirms. Without a running agent the
/// watch already reports the worker, so a failure here needs no second message.
pub(crate) fn keep(owner: &Value, host: &str, name: &str, tool: &str) {
    let _ = (|| -> Result<(), String> {
        let root = Path::new(owner["workspace"].as_str().ok_or("missing manager path")?);
        let roster: Value = state::load(&root.join(".slopmeister-tmp/worker-watch/roster.json"))
            .map_err(|_| "unreadable watch roster")?;
        let ws = roster["workers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["host"] == host)
            .filter_map(|w| w["workspace"].as_str())
            .find(|ws| Path::new(ws).file_name() == Some(name.as_ref()))
            .ok_or("unknown worker")?;
        let inventory = crate::worker::inventory(host)?;
        let agent = crate::redispatch::live(&inventory, ws, tool, "", tool == "agy")?;
        let session = agent["orcaSessionId"].as_str().ok_or("missing session")?;
        enroll(owner, host, Path::new(ws), session)
    })();
}
