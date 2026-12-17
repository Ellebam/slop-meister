use super::{LOST, Result};
use serde_json::{Value, json};
use slop_core::api::{envelope::Operation, hosts};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::{
    fs::{MetadataExt, OpenOptionsExt},
    net::UnixStream,
};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs};

pub(super) const DOWN: &str = "board unreachable";
pub(super) const LIMIT: u64 = 6 * 1024 * 1024;
const REPLY: u64 = 1024 * 1024;
const INVALID: &str = "invalid board settings";

fn home() -> Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("missing HOME")
}

pub(crate) fn directory() -> Result<PathBuf> {
    Ok(env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or(home()?.join(".local/state"))
        .join("slopmeister/board"))
}

// A user-private primary group can write the workspace under umask 002.
fn private_group(gid: u32) -> Option<bool> {
    use slop_core::api::process;
    let lookup = |args: &[&str]| {
        let out = process::run(
            std::process::Command::new("/usr/bin/getent").args(args),
            Duration::from_secs(2),
            1024 * 1024,
        )
        .ok()?;
        (out.code == 0)
            .then(|| String::from_utf8(out.stdout).ok())
            .flatten()
    };
    let uid = rustix::process::getuid().as_raw().to_string();
    let group = gid.to_string();
    let users = lookup(&["passwd"])?;
    let mut matched = None;
    for line in users.lines() {
        let mut fields = line.split(':');
        let name = fields.next()?;
        let user = fields.nth(1)?;
        if fields.next()? == group {
            if user != uid {
                return Some(false);
            }
            matched = Some(name);
        }
    }
    let who = matched?;
    let entries = lookup(&["group", &group])?;
    let fields: Vec<_> = entries.trim_end().split(':').collect();
    Some(
        fields.len() == 4
            && fields[2] == group
            && fields[3].split(',').all(|n| n.is_empty() || n == who),
    )
}

pub(crate) fn read(path: &Path, limit: u64, protected: bool) -> Result<Vec<u8>> {
    use rustix::fs::OFlags;
    let err = "unsafe or missing board file";
    if protected {
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(err);
        }
        let mut own_group = None;
        for part in path.ancestors().skip(1) {
            let m = part.symlink_metadata().map_err(|_| err)?;
            if !m.is_dir()
                || (m.uid() != 0 && m.uid() != rustix::process::getuid().as_raw())
                || match m.mode() & 0o022 {
                    0 => false,
                    _ if m.uid() == 0 && m.mode() & 0o1000 != 0 => false,
                    0o020
                        if m.uid() == rustix::process::getuid().as_raw()
                            && m.gid() == rustix::process::getgid().as_raw() =>
                    {
                        !*own_group.get_or_insert_with(|| private_group(m.gid()).unwrap_or(false))
                    }
                    _ => true,
                }
            {
                return Err(err);
            }
        }
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(path)
        .map_err(|_| err)?;
    let m = file.metadata().map_err(|_| err)?;
    if !m.is_file()
        || m.len() > limit
        || (m.uid() != 0 && m.uid() != rustix::process::getuid().as_raw())
        || (protected && m.mode() & 0o022 != 0)
    {
        return Err(err);
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| err)?;
    if bytes.len() as u64 > limit {
        return Err(err);
    }
    Ok(bytes)
}

pub(super) fn config_dir() -> Result<PathBuf> {
    Ok(slop_core::api::paths::Paths::new(&home()?)
        .map_err(|_| INVALID)?
        .config())
}

fn read_mode(dir: &Path) -> Result<Option<String>> {
    let path = dir.join("board.json");
    if path
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(None);
    }
    slop_core::api::config::board_mode(&read(&path, 4096, true)?).map_err(|_| INVALID)
}

pub(super) fn mode() -> Result<Option<String>> {
    let dir = config_dir()?;
    let selected = read_mode(&dir)?;
    if selected.is_some() || dir.join("hosts.json").try_exists().map_err(|_| INVALID)? {
        return Ok(selected);
    }
    // Before adoption, detect a remote route without ever sending to a legacy endpoint.
    let old = home()?.join(".config/slopmeister");
    let remote = match read_mode(&old)?.as_deref() {
        Some(mode) => mode == "remote",
        None => !hosts::read(&old.join("hosts.json"), hosts::Part::Board)
            .map_err(|_| INVALID)?
            .is_empty(),
    };
    if remote {
        return Err("legacy remote board detected, run slop onboard --adopt-existing");
    }
    Ok(None)
}

pub(super) enum Endpoint {
    Local,
    Socket(PathBuf),
    Remote(String, String),
}

impl Endpoint {
    pub(super) fn resolve(name: Option<&str>, config: Option<&str>) -> Result<Self> {
        let preference = match name {
            None if config.is_some() => Some("remote".to_owned()),
            None => mode()?,
            Some(n) => Some(n.to_owned()),
        };
        match preference.as_deref() {
            Some("local") => return Ok(Self::Local),
            None | Some("remote") => (),
            _ => return Err("unknown board"),
        }
        let path = if let Some(file) = config {
            std::path::absolute(file).map_err(|_| INVALID)?
        } else {
            let dir = config_dir()?;
            let list =
                hosts::read(&dir.join("hosts.json"), hosts::Part::Board).map_err(|_| INVALID)?;
            let Some(host) = list.first() else {
                return if preference.is_some() {
                    Err("no remote board configured")
                } else {
                    Ok(Self::Local)
                };
            };
            let own = hosts::own(&dir.join("host")).map_err(|_| INVALID)?;
            if host != &own {
                return Ok(Self::Remote(host.clone(), own));
            }
            "/etc/slopmeister/decision-board.json".into()
        };
        let settings: std::collections::HashMap<String, String> =
            serde_json::from_slice(&read(&path, 4096, true)?).map_err(|_| INVALID)?;
        if let Some(host) = settings.get("host") {
            Ok(Self::Remote(
                host.clone(),
                settings.get("environment").cloned().unwrap_or_default(),
            ))
        } else {
            let socket = PathBuf::from(settings.get("agent_socket").ok_or(INVALID)?);
            if !socket.is_absolute() {
                return Err(INVALID);
            }
            Ok(Self::Socket(socket))
        }
    }
    pub(super) fn name(&self) -> &'static str {
        if matches!(self, Self::Local) {
            "local"
        } else {
            "remote"
        }
    }
    pub(super) fn call(&self, request: &Value) -> Result<Value> {
        let mutate = matches!(
            request["op"].as_str(),
            Some("post" | "take" | "remove" | "withdraw" | "stop")
        );
        let failed = if mutate { LOST } else { "invalid board reply" };
        let v = match self {
            Self::Remote(host, _) => {
                crate::remote::request(host, Operation::Board, request.clone(), mutate).map_err(
                    |e| match e.as_str() {
                        "remote unreachable" => DOWN,
                        "uncertain_mutation" => LOST,
                        "remote unavailable" if mutate => LOST,
                        _ => "board unavailable",
                    },
                )?
            }
            Self::Local => socket(&directory()?.join("agent.sock"), request, failed, true)?,
            Self::Socket(path) => socket(path, request, failed, false)?,
        };
        if !v.is_object() {
            return Err(failed);
        }
        if v.get("error").is_some() {
            return Err("board refused request");
        }
        Ok(v)
    }
}

fn socket(path: &Path, request: &Value, failed: &'static str, local: bool) -> Result<Value> {
    if local {
        let dir = path.parent().ok_or(INVALID)?;
        let m = dir.symlink_metadata().map_err(|_| DOWN)?;
        if !m.is_dir()
            || m.mode() & 0o077 != 0
            || m.uid() != rustix::process::getuid().as_raw()
            || path.is_symlink()
        {
            return Err(INVALID);
        }
    }
    let bytes = format!("{request}\n");
    if bytes.len() as u64 > LIMIT {
        return Err("board request too large");
    }
    let mut stream = UnixStream::connect(path).map_err(|_| DOWN)?;
    let timeout = Some(Duration::from_secs(15));
    stream.set_write_timeout(timeout).map_err(|_| DOWN)?;
    stream.set_read_timeout(timeout).map_err(|_| DOWN)?;
    stream.write_all(bytes.as_bytes()).map_err(|_| failed)?;
    let mut reply = Vec::new();
    BufReader::new(stream.take(REPLY))
        .read_until(b'\n', &mut reply)
        .map_err(|_| failed)?;
    if reply.last() != Some(&b'\n') {
        return Err(failed);
    }
    serde_json::from_slice(&reply).map_err(|_| failed)
}

pub(super) fn lifecycle(op: &str) -> Result<Value> {
    use std::os::unix::process::CommandExt;
    use std::{
        process::{Command, Stdio},
        time::Instant,
    };
    read_mode(&config_dir()?)?;
    let status = || match Endpoint::Local.call(&json!({"op":"status"})) {
        Ok(mut v) if v["board"] == "local" => {
            v["running"] = true.into();
            Ok(v)
        }
        Err(DOWN) => Ok(json!({"board":"local","running":false})),
        _ => Err("invalid local board status"),
    };
    let current = status()?;
    if op == "status" || (op == "start") == (current["running"] == true) {
        return Ok(current);
    }
    let mut child = if op == "start" {
        Some(
            Command::new(env::current_exe().map_err(|_| INVALID)?)
                .args(["serve", "board", "--local"])
                .current_dir(home()?)
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| "cannot start local board")?,
        )
    } else {
        Endpoint::Local.call(&json!({"op":"stop"}))?;
        None
    };
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if let Some(c) = &mut child
            && c.try_wait().map_err(|_| DOWN)?.is_some()
        {
            break;
        }
        if let Ok(v) = status()
            && (op == "start") == (v["running"] == true)
        {
            return Ok(v);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("local board did not change state")
}
