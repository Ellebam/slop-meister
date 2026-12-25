use super::{Result, source::orca};
use crate::receive::{handle, host, stream::request_id};
use regex::Regex;
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use serde_json::Value;
use std::{
    env,
    io::{ErrorKind, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::LazyLock,
    thread::sleep,
    time::{Duration, Instant},
};

static TARGET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z_][a-z0-9_.-]{0,31}@[A-Za-z0-9][A-Za-z0-9.-]{0,252}$").unwrap()
});
static ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9.:-]{0,252}$").unwrap());

pub(super) struct Sender {
    command: Command,
    child: Option<Child>,
    buffer: Vec<u8>,
    /// The last look at the receiver. A press that is read now can be as old as that.
    seen: Instant,
}
/// The reason behind an Orca error code.
fn reason(code: &str) -> &'static str {
    let has = |words: &[&str]| words.iter().any(|w| code.contains(w));
    if matches!(
        code,
        "terminal_handle_stale" | "terminal_gone" | "terminal_not_found" | "terminal_exited"
    ) {
        "gone"
    } else if has(&["timeout"]) {
        "timeout"
    } else if has(&["busy", "overloaded"]) {
        "busy"
    } else if has(&[
        "unavailable",
        "disconnected",
        "asleep",
        "waking",
        "connection_failed",
        "open_failed",
    ]) {
        "offline"
    } else {
        "failed"
    }
}

/// Opens a session in Orca, or says why it did not open.
fn reveal(node: &str, term: &str, deadline: Instant) -> std::result::Result<(), &'static str> {
    if !host(node) || !handle(term) {
        return Err("failed");
    }
    let local = env::var("IKARUS_HOST").is_ok_and(|s| s == node);
    let env = if local { "local" } else { node };
    let ask = |args: &[&str]| {
        let left = deadline.saturating_duration_since(Instant::now());
        // The page has given up by then, so nothing may open any more.
        if left.is_zero() {
            return Err("timeout");
        }
        orca(&[args, &["--environment", env]].concat(), left).map_err(|e| {
            if Instant::now() + Duration::from_millis(100) >= deadline {
                "timeout"
            } else {
                reason(&e.to_string())
            }
        })
    };
    let result = ask(&["terminal", "list"])?;
    if !result["terminals"].as_array().is_some_and(|list| {
        list.iter()
            .any(|t| t["handle"] == term && t["orphaned"] != true && t["connected"] == true)
    }) {
        return Err("gone");
    }
    if ask(&["terminal", "switch", "--terminal", term])?["focus"]["navigated"] == true {
        Ok(())
    } else {
        Err("failed")
    }
}

impl Sender {
    pub(super) fn new(home: &Path) -> Result<Option<Self>> {
        let Ok(target) = env::var("IKARUS_SEND_TARGET") else {
            return Ok(None);
        };
        let alias = env::var("IKARUS_SEND_HOST_KEY_ALIAS").unwrap_or_default();
        if !TARGET.is_match(&target) || !alias.is_empty() && !ALIAS.is_match(&alias) {
            return Err("destination".into());
        }
        let mut command = Command::new("/usr/bin/ssh");
        command
            .env_remove("CREDENTIALS_DIRECTORY")
            .args(["-F", "/dev/null", "-T", "-i"])
            .arg(home.join(".ssh/ikarus-sender"));
        for option in [
            "IdentitiesOnly=yes",
            "IdentityAgent=none",
            "BatchMode=yes",
            "CertificateFile=none",
            "StrictHostKeyChecking=yes",
            "ClearAllForwardings=yes",
            "ForwardAgent=no",
            "PermitLocalCommand=no",
            "ControlMaster=no",
            "ControlPath=none",
            "ConnectTimeout=5",
            "ServerAliveInterval=5",
            "ServerAliveCountMax=1",
            "PreferredAuthentications=publickey",
        ] {
            command.args(["-o", option]);
        }
        if !alias.is_empty() {
            command.arg("-o").arg(format!("HostKeyAlias={alias}"));
        }
        let known = env::var("IKARUS_KNOWN_HOSTS")
            .unwrap_or_else(|_| home.join(".ssh/ikarus-known_hosts").display().to_string());
        if !known.starts_with('/') || known.contains(['"', '\r', '\n', '%', '$', '\\']) {
            return Err("known hosts".into());
        }
        command
            .arg("-o")
            .arg(format!("UserKnownHostsFile=\"{known}\""))
            .args([&target, "snapshot-stream"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        Ok(Some(Self {
            command,
            child: None,
            buffer: vec![],
            seen: Instant::now(),
        }))
    }

    fn close(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.buffer.clear();
    }
    pub(super) fn send(&mut self, value: &Value) -> Result<()> {
        let result = self.exchange(value);
        if result.is_err() {
            self.close()
        }
        result
    }
    fn exchange(&mut self, value: &Value) -> Result<()> {
        if self.child.is_none() {
            self.child = Some(self.command.spawn()?);
            self.seen = Instant::now();
            let c = self.child.as_ref().ok_or("child")?;
            let stdin = c.stdin.as_ref().ok_or("stdin")?;
            let stdout = c.stdout.as_ref().ok_or("stdout")?;
            fcntl_setfl(stdin, fcntl_getfl(stdin)? | OFlags::NONBLOCK)?;
            fcntl_setfl(stdout, fcntl_getfl(stdout)? | OFlags::NONBLOCK)?;
        }
        let child = self.child.as_mut().ok_or("child")?;
        let stdin = child.stdin.as_mut().ok_or("stdin")?;
        let stdout = child.stdout.as_mut().ok_or("stdout")?;
        let mut frame = value.clone();
        frame["showReady"] = true.into();
        let mut outbound = serde_json::to_vec(&frame)?;
        if outbound.len() > crate::receive::LIMIT {
            return Err("size".into());
        }
        outbound.push(b'\n');
        let mut written = 0;
        let deadline = Instant::now() + Duration::from_secs(15);
        let sequence = value["sequence"].to_string();
        while Instant::now() < deadline {
            if written < outbound.len() {
                match stdin.write(&outbound[written..]) {
                    Ok(0) => return Err("closed".into()),
                    Ok(n) => written += n,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => (),
                    Err(e) => return Err(e.into()),
                }
                if written < outbound.len() {
                    sleep(Duration::from_millis(5));
                    continue;
                }
            }
            if let Some(pos) = self.buffer.iter().position(|b| *b == b'\n') {
                let line = String::from_utf8(self.buffer.drain(..=pos).collect())?;
                let fields: Vec<_> = line.split_ascii_whitespace().collect();
                match fields.as_slice() {
                    ["Snapshot", "accepted", rev, seq]
                        if *seq == sequence
                            && (*rev == "unreleased"
                                || rev.len() == 40
                                    && rev.bytes().all(|b| b.is_ascii_hexdigit())) =>
                    {
                        self.seen = Instant::now();
                        return Ok(());
                    }
                    ["Show", id, node, term] if request_id(id) => {
                        // The page waits eight seconds from the press.
                        let deadline = self.seen + Duration::from_secs(7);
                        let result = match reveal(node, term, deadline) {
                            Ok(()) => "ok".into(),
                            Err(reason) => format!("fail {reason}"),
                        };
                        outbound = format!("ShowResult {id} {result}\n").into_bytes();
                        written = 0;
                    }
                    _ => return Err("reply".into()),
                }
                continue;
            }
            let mut chunk = [0; 512];
            match stdout.read(&mut chunk) {
                Ok(0) => return Err("closed".into()),
                Ok(n) if self.buffer.len() + n <= 4096 => {
                    self.buffer.extend_from_slice(&chunk[..n])
                }
                Ok(_) => return Err("line".into()),
                Err(e) if e.kind() == ErrorKind::WouldBlock => sleep(Duration::from_millis(10)),
                Err(e) => return Err(e.into()),
            }
        }
        Err("deadline".into())
    }
}
impl Drop for Sender {
    fn drop(&mut self) {
        self.close()
    }
}
