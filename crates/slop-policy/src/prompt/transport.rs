use super::{Launch, session_id};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use serde_json::Value;
use slop_core::api::validate;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SEND: Duration = Duration::from_secs(8);
const MAX_OUTPUT: usize = 4 * 1024 * 1024;

pub(super) struct Route<'a> {
    host: Option<&'a str>,
    bot: &'a str,
    terminal: &'a str,
    orca: &'a Path,
}

impl<'a> Route<'a> {
    pub fn new(route: &'a str, terminal: &'a str, orca: &'a Path) -> Option<Self> {
        if !terminal
            .strip_prefix("term_")
            .is_some_and(|s| validate::is_word(s, 128))
        {
            return None;
        }
        let (host, bot) = if route.starts_with("bot:") {
            (None, route)
        } else {
            let (h, b) = route.split_once(':')?;
            if !validate::is_slug(h, 64) || matches!(h, "local" | "bot") {
                return None;
            }
            (Some(h), b)
        };
        if !validate::is_bot(bot) {
            return None;
        }
        Some(Self {
            host,
            bot,
            terminal,
            orca,
        })
    }

    pub fn paired(&self) -> bool {
        self.host.is_some()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(self.orca);
        cmd.env_remove("ORCA_ENVIRONMENT")
            .env_remove("ORCA_PAIRING_CODE")
            .args(args)
            .arg("--json");
        cmd
    }

    fn read(&self, args: &[&str], until: Instant) -> Option<Value> {
        let timeout = until.checked_duration_since(Instant::now())?.min(SEND);
        let output = slop_core::process::run(&mut self.command(args), timeout, MAX_OUTPUT).ok()?;
        if output.code != 0 {
            return None;
        }
        result(&output.stdout)
    }

    pub fn send(&self, body: &str, question: bool, until: Instant) -> bool {
        let mut args = vec!["orchestration", "send"];
        if let Some(host) = self.host {
            args.extend(["--on", host]);
        }
        args.extend([
            "--from",
            self.terminal,
            "--to",
            self.bot,
            "--type",
            if question { "question" } else { "status" },
            "--subject",
            "Permission prompt waiting",
            "--body-file",
            "-",
        ]);
        send(
            self.command(&args),
            body.as_bytes(),
            until.min(Instant::now() + SEND),
        )
        .and_then(|v| v.get("messageId")?.as_str().map(|id| !id.is_empty()))
            == Some(true)
    }

    pub fn own_run(&self, until: Instant) -> Option<String> {
        let current = self.read(
            &["orchestration", "run-current", "--from", self.terminal],
            until,
        )?;
        let id = current["runId"].as_str()?;
        id.strip_prefix("run_")
            .is_some_and(|s| validate::is_word(s, 128))
            .then(|| format!("run:{id}"))
    }

    pub fn wait(
        &self,
        run: &str,
        key: &str,
        launch: &Launch,
        until: Instant,
    ) -> Option<&'static str> {
        while Instant::now() < until {
            let inbox = self.read(
                &[
                    "orchestration",
                    "inbox",
                    "--terminal",
                    run,
                    "--limit",
                    "500",
                    "--full",
                ],
                until,
            )?;
            for mail in inbox["messages"].as_array()? {
                if let Some(word) = reply(mail, run, key) {
                    return (launch.current() && Instant::now() < until).then_some(word);
                }
            }
            std::thread::sleep(
                Duration::from_secs(1).min(until.saturating_duration_since(Instant::now())),
            );
        }
        None
    }
}

// Paired replies have no thread. Only the pinned destination received this action's
// random key. A sender label alone cannot authorize an answer.
fn reply(mail: &Value, run: &str, key: &str) -> Option<&'static str> {
    if mail["to_handle"] != run {
        return None;
    }
    let sender = mail["from_handle"]
        .as_str()?
        .strip_prefix("orca_session_id:")?;
    let (id, host) = sender.split_once(" on ")?;
    if !session_id(id) || host.is_empty() {
        return None;
    }
    let body = mail["body"].as_str()?;
    let body = body
        .strip_suffix("\r\n")
        .or_else(|| body.strip_suffix('\n'))
        .unwrap_or(body);
    ["allow", "deny", "pass"]
        .into_iter()
        .find(|word| body == format!("{word} {key}"))
}

fn result(data: &[u8]) -> Option<Value> {
    let mut envelope: Value = serde_json::from_slice(data).ok()?;
    (envelope["ok"] == true && envelope["result"].is_object()).then(|| envelope["result"].take())
}

// Core's read-only runner closes stdin. Keep this send bounded even if the child
// stops reading a large writer request or a descendant holds its output open.
fn send(mut cmd: Command, mut input: &[u8], until: Instant) -> Option<Value> {
    until.checked_duration_since(Instant::now())?;
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    let done = (|| -> Option<bool> {
        let mut out = child.stdout.take()?;
        let stdin = child.stdin.as_ref()?;
        fcntl_setfl(stdin, fcntl_getfl(stdin).ok()? | OFlags::NONBLOCK).ok()?;
        fcntl_setfl(&out, fcntl_getfl(&out).ok()? | OFlags::NONBLOCK).ok()?;
        let mut buf = [0; 8192];
        while Instant::now() < until {
            let mut active = false;
            if let Some(pipe) = child.stdin.as_mut() {
                match pipe.write(input) {
                    Ok(n) if n > 0 => {
                        input = &input[n..];
                        active = true;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    _ => return None,
                }
                if input.is_empty() {
                    child.stdin.take();
                }
            }
            match out.read(&mut buf) {
                Ok(0) if input.is_empty() => {
                    if let Some(exit) = child.try_wait().ok()? {
                        return Some(exit.success());
                    }
                }
                Ok(n) if n > 0 && bytes.len() + n <= MAX_OUTPUT => {
                    bytes.extend_from_slice(&buf[..n]);
                    active = true;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                _ => return None,
            }
            if !active {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        None
    })();
    match done {
        Some(true) => result(&bytes),
        Some(false) => None,
        None => {
            let group = rustix::process::Pid::from_child(&child);
            if rustix::process::kill_process_group(group, rustix::process::Signal::KILL).is_err() {
                let _ = child.kill();
            }
            let _ = child.wait();
            None
        }
    }
}
