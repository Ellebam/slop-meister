use super::{Options, input, pin::Pin, session};
use crate::{api::Renderer, clients, remote, workspace};
use serde_json::{Value, json};
use slop_core::api::{process, release::Digest, state};
use std::{env, path::Path, time::Duration};

const TOOLS: [&str; 3] = ["claude", "codex", "agy"];

pub(super) fn login(home: &Path, ws: &Path) -> Result<std::path::PathBuf, String> {
    use std::{os::unix::fs::MetadataExt, path::PathBuf};
    let error = "invalid private proof home";
    let login = PathBuf::from(env::var_os("SLOP_PROOF_LOGIN_HOME").ok_or(error)?);
    let sha = env::var("SLOP_PROOF_COMMIT").map_err(|_| error)?;
    let meta = login.metadata().map_err(|_| error)?;
    if env::var_os("SLOP_PROOF_HOME").as_deref() != Some(home.as_os_str())
        || sha.len() != 40
        || !sha
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        || home.parent().and_then(Path::file_name) != Some(sha.as_ref())
        || home == login
        || !ws.starts_with(home)
        || !login.is_absolute()
        || login.canonicalize().map_err(|_| error)? != login
        || !meta.is_dir()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.mode() & 0o022 != 0
    {
        return Err(error.into());
    }
    workspace::private(home)?;
    Ok(login)
}

// Every Claude start uses the account that is active in Orca. The caller can still run on an older
// one or, over SSH, name none. Without an active account only a folder of its own counts.
pub(super) fn claude_profile(offline: bool) -> Result<Option<std::path::PathBuf>, String> {
    let own = env::var_os("CLAUDE_CONFIG_DIR").map(std::path::PathBuf::from);
    let list = ["account", "list", "--agent", "claude"];
    let accounts = match clients::orca_raw(&list, Duration::from_secs(30)) {
        // A dispatcher also starts without a running Orca.
        Err(e) if offline && matches!(e.code(), "unavailable" | "runtime_unavailable") => {
            return Ok(own);
        }
        // An older Orca has no Claude accounts.
        Err(e) if e.code() == "invalid_argument" => Value::Null,
        reply => reply.map_err(|e| e.legacy_message())?,
    };
    let id = &accounts["activeAccountId"];
    let mut rows = accounts["accounts"].as_array().into_iter().flatten();
    let active = rows.find(|a| a["id"] == *id).unwrap_or(&Value::Null);
    if id.is_null() || active["runsOnSystemDefault"] == true {
        return Ok(own.filter(|dir| dir.iter().all(|part| part != "claude-profiles")));
    }
    let dir = Path::new(active["home"].as_str().unwrap_or_default());
    if !dir.is_absolute() || !dir.is_dir() {
        return Err("invalid active Claude profile".into());
    }
    Ok(Some(dir.into()))
}

fn probe(home: &Path, tool: &str, digest: &Digest, render: Renderer) -> Result<(), String> {
    let o = Options {
        repo: None,
        plot: "slopmeister".into(),
        name: format!("slopmeister-start-{}", clients::uuid()),
        slot: false,
        flags: [
            ("directory".into(), vec![]),
            ("tool".into(), vec![tool.into()]),
            ("confirm-timeout".into(), vec!["90".into()]),
        ]
        .into(),
        native: vec![],
    };
    o.validate()?;
    let ws = input::sessions(home)?.join(&o.name);
    let prompt = format!(
        "Mode: freeform\n\nOne-turn release check {}. No tools, edits or messages. Return only a short opening for this exercise. Make notes survive an app restart. Compare local storage and sync across devices and recommend a choice in Your call. Proof needs a phone only the owner can unlock. Use these headings in order, one sentence each: Goal, Plan, New, Your call, Risk, Proof, Details.",
        o.name
    );
    let mut written = None;
    let result = session::run(
        &o,
        render,
        Some(&prompt),
        None,
        None,
        &mut written,
        Some(digest),
    );
    if written.is_some() {
        // Even a timeout can leave a terminal. Require the exact task, prompt
        // and terminal saved by this attempt before closing anything.
        let pending: Value = state::load(&workspace::location(&ws)?.join("pending.json"))
            .map_err(|_| "missing probe record")?;
        let text = input::source(&o, None, None, Some(&prompt))?;
        let handle = pending["terminal"]
            .as_str()
            .ok_or("missing probe terminal")?;
        if pending["task"] != o.name
            || pending["workspace"] != json!(ws)
            || pending["tool"] != tool
            || pending["kickoff_sha256"] != workspace::hash(text.as_bytes())
            || result.as_ref().is_ok_and(|r| r["terminal"] != handle)
        {
            return Err("unowned probe".into());
        }
        clients::stop(&ws, home, &o.name, Some(handle))?;
        workspace::remove(&ws, false, None)?;
    }
    let reply = result?;
    if reply["confirmed"] != true
        || reply["release"] != digest.as_str()
        || reply["tool"] != tool
        || reply["workspace"] != json!(ws)
    {
        return Err("unexpected probe result".into());
    }
    Ok(())
}

fn receipt(digest: &Digest, nonce: &str) -> Value {
    json!({"release":digest.as_str(),"run":nonce,"tools":TOOLS,"modes":{"claude":"bypassPermissions","codex":"never/danger-full-access","agy":"always-proceed"}})
}

fn host(digest: &Digest, nonce: &str, render: Renderer) -> Result<Value, String> {
    let home = env::var_os("HOME").ok_or("missing HOME")?;
    let home = Path::new(&home);
    let exe = env::current_exe().map_err(|_| "missing binary")?;
    if Digest::of(&exe).as_ref().ok() != Some(digest) || Pin::select(None)?.release != *digest {
        return Err("wrong installed candidate".into());
    }
    clients::orca(&["repo", "list"]).map_err(|_| "Orca unavailable")?;
    if TOOLS
        .iter()
        .any(|tool| clients::binary(tool, home).is_none())
    {
        return Err("missing client".into());
    }
    for tool in TOOLS {
        probe(home, tool, digest, render).map_err(|reason| {
            // Never forward a native error or transcript to the release caller.
            let stage = match reason.as_str() {
                "unexpected first reply" | "missing first reply" => "first reply",
                "wrong permission mode" => "permission check",
                "delivery unconfirmed, check the terminal then use --confirm" => "confirmation",
                "unconfirmed terminal stop" | "terminal closure not confirmed" => "cleanup",
                _ => "launch",
            };
            let rule = reason.strip_prefix(clients::WRONG);
            let stage = rule.map_or(stage.into(), |rule| format!("first reply: {rule}"));
            let stage = if reason_is_fixed(&stage) {
                stage
            } else {
                "first reply".into()
            };
            format!("{tool} live start failed during {stage}")
        })?;
    }
    if Pin::select(None)?.release != *digest {
        return Err("candidate changed".into());
    }
    Ok(receipt(digest, nonce))
}

/// The only reasons that a live check may print. `xtask` reads the same list.
pub(crate) fn reason_is_fixed(reason: &str) -> bool {
    include_str!("live-reasons.txt")
        .lines()
        .any(|fixed| fixed == reason)
}

/// The line in which the other host names the tool and the stage. Anything else stays unnamed.
fn failure(output: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(output).ok()?;
    let line = v["error"].as_str()?;
    let (tool, stage) = line.split_once(" live start failed during ")?;
    (TOOLS.contains(&tool) && reason_is_fixed(stage)).then(|| line.into())
}

fn complete(output: &[u8], digest: &Digest, nonce: &str) -> bool {
    serde_json::from_slice::<Value>(output)
        .is_ok_and(|v| v == json!({"v":1,"ok":true,"exit_code":0,"result":receipt(digest,nonce)}))
}

pub(crate) fn run(args: &[&str], paid: bool, render: Renderer) -> Result<Value, String> {
    if !paid || env::var_os("CI").is_some() || env::var_os("GITHUB_ACTIONS").is_some() {
        return Err("live starts require local --paid".into());
    }
    match args {
        [digest, nonce] if slop_core::api::validate::is_uuid_lower(nonce) => {
            host(&Digest::try_from(digest.to_string())?, nonce, render)
        }
        [mac, linux, alias, nonce]
            if cfg!(target_os = "macos") && slop_core::api::validate::is_uuid_lower(nonce) =>
        {
            let mac = Digest::try_from(mac.to_string())?;
            let linux = Digest::try_from(linux.to_string())?;
            let home = env::var_os("HOME").ok_or("missing HOME")?;
            let mut ssh = remote::route(Path::new(&home), alias)?;
            let local = host(&mac, nonce, render)?;
            // Only validated hex and a UUID cross the remote shell boundary.
            let sha = linux.as_str();
            ssh.arg(format!("test \"$(sha256sum .local/bin/slop)\" = '{sha}  .local/bin/slop' && exec .local/bin/slop --json worker live-starts --paid {sha} {nonce}"));
            let out = process::run(&mut ssh, Duration::from_secs(720), 8192)
                .map_err(|_| "remote start failed")?;
            if let Some(line) = failure(&out.stdout) {
                return Err(format!("Linux: {line}"));
            }
            if out.code != 0
                || !complete(&out.stdout, &linux, nonce)
                || Pin::select(None)?.release != mac
            {
                return Err("missing remote replies or changed candidate".into());
            }
            Ok(json!({"mac":local,"linux":receipt(&linux,nonce)}))
        }
        _ => Err("expected local release candidates and run ID".into()),
    }
}

#[test]
fn rejects_partial_stale_or_failed_host() {
    let digest = Digest::try_from("a".repeat(64)).unwrap();
    let mut response = json!({"v":1,"ok":true,"exit_code":0,"result":receipt(&digest,"new")});
    let valid = |v: &Value| complete(v.to_string().as_bytes(), &digest, "new");
    assert!(valid(&response));
    for field in ["run", "release", "tools", "modes"] {
        let mut bad = response.clone();
        bad["result"][field] = json!("old");
        assert!(!valid(&bad));
    }
    response["result"]["tools"].as_array_mut().unwrap().pop();
    assert!(!valid(&response));
    response["result"]["tools"] = json!(TOOLS);
    response["exit_code"] = json!(1);
    assert!(!valid(&response));
}

#[test]
fn names_only_the_fixed_reason_of_the_other_host() {
    let read = |error: &str| {
        failure(
            json!({"v":1,"ok":false,"error":error})
                .to_string()
                .as_bytes(),
        )
    };
    let line = "codex live start failed during first reply: missing storage alternatives";
    assert_eq!(read(line).as_deref(), Some(line));
    for other in [
        "missing client",
        "other live start failed during launch",
        "codex live start failed during first reply: \"Keep notes.\"",
        "codex live start failed during first reply: my private words",
        "codex live start failed during my private words",
        &format!("codex live start failed during {}", "word ".repeat(20)),
    ] {
        assert_eq!(read(other), None, "{other}");
    }
    assert_eq!(failure(b"codex live start failed during launch"), None);
}
