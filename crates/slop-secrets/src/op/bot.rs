use crate::tier::{self, Result};
use serde_json::Value;
use slop_core::api::{hex, hosts, paths::Paths, release::Digest, validate};
use std::{
    env, fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

const BAD: &str = "unverified bot home or chat";

pub(crate) fn installed() -> Result<Option<Value>> {
    let cwd = env::current_dir().map_err(|_| BAD)?;
    let Some(home) = env::var_os("HOME").map(std::path::PathBuf::from) else {
        return Ok(None);
    };
    let root = home.join(".orca/bots");
    if !cwd.starts_with(&root) || cwd == root {
        return Ok(None);
    }
    if cwd.parent() != Some(&root)
        || tier::home()? != home
        || !env::var("ORCA_AGENT_SESSION_ID").is_ok_and(|id| validate::is_word(&id, 128))
    {
        return Err(BAD);
    }
    let paths = Paths::new(&home).map_err(|_| BAD)?;
    let path = cwd.join(".slop/bot.json");
    let bytes = tier::private(&path).map_err(|_| BAD)?;
    let ledger: Value = serde_json::from_slice(
        &tier::private(&paths.state().join("install.json")).map_err(|_| BAD)?,
    )
    .map_err(|_| BAD)?;
    let digest: Vec<u8> =
        serde_json::from_value(ledger["files"][path.to_str().ok_or(BAD)?].clone())
            .map_err(|_| BAD)?;
    if hex::encode(&digest) != hex::sha256(&bytes) {
        return Err(BAD);
    }
    let profile: Value = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
    // A home skipped after a roster change may still have its old install receipt.
    let overlay = paths.overlay_root().map_err(|_| BAD)?;
    let nested = overlay.join("slop/bots.toml");
    let manifest = if nested.try_exists().map_err(|_| BAD)? {
        nested
    } else {
        overlay.join("bots.toml")
    };
    if profile["manifest"] != Digest::of(&manifest).map_err(|_| BAD)?.as_str() {
        return Err(
            "unverified bot profile: roster changed. Review slop install --diff and refresh the bot profiles with slop install",
        );
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(cwd.join("bot.json"))
        .map_err(|_| BAD)?;
    let meta = file.metadata().map_err(|_| BAD)?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.len() > 65536
    {
        return Err(BAD);
    }
    let record: Value = serde_json::from_reader(file.take(65536)).map_err(|_| BAD)?;
    let host = match hosts::own(&paths.config().join("host")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            hosts::own(&home.join(".config/slopmeister/host"))
        }
        result => result,
    }
    .map_err(|_| BAD)?;
    let tool = match record["agent"].as_str().ok_or(BAD)? {
        "antigravity" => "agy",
        t => t,
    };
    if record["id"].as_str().is_none_or(str::is_empty)
        || profile["id"] != record["id"]
        || profile["name"] != record["name"]
        || profile["host"] != host
        || profile["tool"] != tool
        || profile["release"]
            != Digest::of(&env::current_exe().map_err(|_| BAD)?)
                .map_err(|_| BAD)?
                .as_str()
    {
        return Err(BAD);
    }
    Ok(Some(profile))
}
