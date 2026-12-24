use crate::tier::{self, Result};
use serde_json::Value;
use slop_core::api::{hex, hosts, paths::Paths, release::Digest, validate};
use std::{
    env, fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

pub(crate) fn installed() -> Result<Option<Value>> {
    let cwd =
        env::current_dir().map_err(|_| "unverified bot home: current directory unavailable")?;
    let Some(home) = env::var_os("HOME").map(std::path::PathBuf::from) else {
        return Ok(None);
    };
    let root = home.join(".orca/bots");
    if !cwd.starts_with(&root) || cwd == root {
        return Ok(None);
    }
    if cwd.parent() != Some(&root) {
        return Err("unverified bot home: current directory is not a bot home");
    }
    if tier::home()? != home {
        return Err("unverified bot home: HOME path is not canonical");
    }
    if !env::var("ORCA_AGENT_SESSION_ID").is_ok_and(|id| validate::is_word(&id, 128)) {
        return Err("unverified bot home: missing or invalid chat session id");
    }
    let paths = Paths::new(&home).map_err(|_| "unverified bot home: invalid home paths")?;
    let path = cwd.join(".slop/bot.json");
    let bytes = tier::private(&path)
        .map_err(|_| "unverified bot home: .slop/bot.json is missing or unsafe")?;
    let ledger: Value = serde_json::from_slice(
        &tier::private(&paths.state().join("install.json"))
            .map_err(|_| "unverified bot home: install.json is missing or unsafe")?,
    )
    .map_err(|_| "unverified bot home: install.json is invalid JSON")?;
    let digest: Vec<u8> = serde_json::from_value(
        ledger["files"][path
            .to_str()
            .ok_or("unverified bot home: non-UTF-8 bot profile path")?]
        .clone(),
    )
    .map_err(|_| "unverified bot home: install ledger entry missing")?;
    if hex::encode(&digest) != hex::sha256(&bytes) {
        return Err("unverified bot home: install ledger digest mismatch");
    }
    let profile: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "unverified bot home: bot profile JSON is invalid")?;
    // A home skipped after a roster change may still have its old install receipt.
    let overlay = paths
        .overlay_root()
        .map_err(|_| "unverified bot home: overlay root unavailable")?;
    let nested = overlay.join("slop/bots.toml");
    let manifest = if nested
        .try_exists()
        .map_err(|_| "unverified bot home: bot manifest unreadable")?
    {
        nested
    } else {
        overlay.join("bots.toml")
    };
    if profile["manifest"]
        != Digest::of(&manifest)
            .map_err(|_| "unverified bot home: bot manifest unreadable")?
            .as_str()
    {
        return Err(
            "unverified bot profile: roster changed. Review ikarus install --diff and refresh the bot profiles with ikarus install",
        );
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(cwd.join("bot.json"))
        .map_err(|_| "unverified bot home: bot.json is missing or unreadable")?;
    let meta = file
        .metadata()
        .map_err(|_| "unverified bot home: bot.json metadata unreadable")?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.len() > 65536
    {
        return Err("unverified bot home: bot.json has unsafe metadata");
    }
    let record: Value = serde_json::from_reader(file.take(65536))
        .map_err(|_| "unverified bot home: bot.json is invalid JSON")?;
    let host = match hosts::own(&paths.config().join("host")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            hosts::own(&home.join(".config/slopmeister/host"))
        }
        result => result,
    }
    .map_err(|_| "unverified bot home: local host alias is missing or invalid")?;
    if record["id"].as_str().is_none_or(str::is_empty) || profile["id"] != record["id"] {
        return Err("unverified bot home: bot id mismatch");
    }
    if profile["name"] != record["name"] {
        return Err("unverified bot home: bot name mismatch");
    }
    if profile["host"] != host {
        return Err("unverified bot home: bot host mismatch");
    }
    if !matches!(
        record["agent"].as_str(),
        Some("antigravity" | "agy" | "claude" | "codex" | "opencode")
    ) {
        return Err("unverified bot home: unsupported bot agent");
    }
    let exe = env::current_exe().map_err(|_| "unverified bot home: current binary unavailable")?;
    if profile["release"]
        != Digest::of(&exe)
            .map_err(|_| "unverified bot home: current binary digest unavailable")?
            .as_str()
    {
        return Err("unverified bot home: binary release mismatch");
    }
    Ok(Some(profile))
}
