use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["receive"],
    flags: &[],
}];

use crate::board::Result;
use serde_json::{Value, json};
use slop_core::api::lock::Lock;
use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, fchown},
    path::Path,
};

pub(crate) const LIMIT: usize = 512 * 1024;

pub(crate) fn host(name: &str) -> bool {
    name.len() <= 31
        && name != "cursor"
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub(crate) fn publish(dir: &Path, name: &str, snapshot: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(snapshot)?;
    if bytes.len() > LIMIT || !host(name) || !dir.is_absolute() {
        return Err("invalid snapshot".into());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o750)
        .create(dir)?;
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.mode() & 0o022 != 0 {
        return Err("unsafe directory".into());
    }
    let _guard = Lock::acquire(&dir.join(format!(".{name}.lock")))?;
    let target = dir.join(format!("{name}.json"));
    match target.symlink_metadata() {
        Ok(m) if m.is_file() && m.nlink() == 1 => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        _ => return Err("unsafe target".into()),
    }
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&bytes)?;
    fchown(file.as_file(), None, Some(meta.gid()))?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o640))?;
    file.persist(target)?;
    Ok(())
}

pub(crate) fn start(args: &clap::ArgMatches) -> Result<()> {
    let operands: Vec<_> = args
        .get_many::<OsString>("operands")
        .ok_or("destination")?
        .collect();
    let [dir, name] = operands.as_slice() else {
        return Err("destination".into());
    };
    let name = name.to_str().filter(|n| host(n)).ok_or("sender")?;
    let stream = match env::var("SSH_ORIGINAL_COMMAND")?.as_str() {
        "snapshot-stream" => true,
        "snapshot" => false,
        _ => return Err("command".into()),
    };
    let dir = Path::new(dir);
    if !dir.is_absolute()
        || env::var("IKARUS_SENDERS").is_ok_and(|s| !s.split(',').any(|n| n == name))
    {
        return Err("unselected sender".into());
    }
    stream::run(dir, name, stream)
}

pub(crate) mod platform;
pub(crate) mod snapshot;
pub(crate) mod stream;
use rustix::fs::OFlags;
use snapshot::{millis, now, project};
use std::os::unix::fs::OpenOptionsExt;
pub(crate) fn read(dir: &Path, node: &str) -> Result<Value> {
    if !host(node) {
        return Err("node".into());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(dir.join(format!("{node}.json")))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > LIMIT as u64 {
        return Err("snapshot".into());
    }
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err("size".into());
    }
    let mut value = project(&serde_json::from_slice(&bytes)?, node, &Value::Null)?;
    value["receivedAt"] = json!(
        meta.modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis()
    );
    Ok(value)
}

pub(crate) fn fresh(s: &Value) -> bool {
    let t = now();
    [s["receivedAt"].as_i64(), millis(&s["host"]["sampledAt"])]
        .into_iter()
        .all(|v| v.is_some_and(|at| (0..=25000).contains(&(t - at))))
}
pub(crate) fn handle(s: &str) -> bool {
    s != "remote"
        && s.len() <= 128
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
}

/// The address behind an `http://127.0.0.1:PORT` setting. Nothing else is asked without encryption.
pub(crate) fn loopback(url: &str) -> Option<std::net::SocketAddr> {
    url.trim_end_matches('/')
        .strip_prefix("http://")
        .and_then(|s| s.parse::<std::net::SocketAddr>().ok())
        .filter(|s| s.ip() == std::net::Ipv4Addr::LOCALHOST && s.port() != 0)
}

/// Why a session did not open. The page has one sentence for each word.
pub(crate) fn reason(word: &str) -> &'static str {
    ["gone", "timeout", "offline", "busy"]
        .into_iter()
        .find(|r| *r == word)
        .unwrap_or("failed")
}

/// Whether a session can open. A late host still names its sessions, and Orca itself knows whether they are there.
pub(crate) fn target(dir: &Path, node: &str, term: &str) -> std::result::Result<(), &'static str> {
    let s = read(dir, node).map_err(|_| "offline")?;
    // Without the list of sessions a missing one is not known to be closed.
    if s["host"]["sources"]["terminals"] != true {
        return Err("offline");
    }
    let id = format!("{node}:{term}");
    let mut matches = s["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["id"] == id);
    let open = matches.next().is_some_and(|r| {
        r["status"] == "connected" && !matches!(r["role"].as_str(), Some("bot" | "dispatcher"))
    }) && matches.next().is_none();
    if open && handle(term) {
        Ok(())
    } else {
        Err("gone")
    }
}
