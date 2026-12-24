pub(crate) mod origin;
#[cfg(test)]
mod tests;

use crate::tier::{self, Result};
use rustix::{
    process::{Signal, getpid, kill_process},
    thread::{Timespec, nanosleep},
    time::{ClockId, clock_gettime},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    sync::atomic::{AtomicI32, Ordering},
    time::Duration,
};
use ureq::{
    Agent, Error,
    config::Config,
    http::Uri,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport},
    },
};

const INVALID: &str = "Home Assistant returned an invalid reply";
const FAILED: &str = "Home Assistant did not take the question";
const DENIED: &str = "denied";
// Home Assistant closes the question after WINDOW, which the question names. The command
// reads a little longer, so a press in the last second still counts.
const WINDOW: Duration = Duration::from_secs(1800);
const WAIT: Duration = Duration::from_secs(WINDOW.as_secs() + 10);
const WITHDRAW: Duration = Duration::from_secs(2);
const EXCHANGE: Duration = Duration::from_secs(5);
const INTERVAL: Duration = Duration::from_secs(2);
// Apple refuses a push above 4096 bytes, and Home Assistant adds the buttons to this body.
const MAX_MESSAGE: usize = 3500;
const MAX_REASON: usize = 160;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    ask_url: String,
    answer_url: String,
    token: String,
}
fn safe(url: &str) -> bool {
    let Ok(uri) = url.parse::<Uri>() else {
        return false;
    };
    uri.authority()
        .is_some_and(|s| !s.as_str().contains('@') && !s.host().is_empty())
        && (uri.scheme_str() == Some("https")
            || (uri.scheme_str() == Some("http") && uri.host() == Some("127.0.0.1")))
}
fn quote(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if !arg.is_empty()
                && arg
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
            {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', "'\"'\"'"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) struct Request<'a> {
    pub reason: &'a str,
    pub args: &'a [String],
    pub references: &'a [(String, String)],
    pub files: &'a [String],
    pub literals: &'a [String],
}
fn question(r: &Request<'_>, session: &str, id: &str) -> Result<Vec<u8>> {
    let reason = r.reason.split_whitespace().collect::<Vec<_>>().join(" ");
    if reason.is_empty() || reason.chars().count() > MAX_REASON || reason.contains(char::is_control)
    {
        return Err("a one-line reason of at most 160 characters is required");
    }
    let cwd = std::env::current_dir().map_err(|_| FAILED)?;
    let cwd = cwd
        .to_str()
        .filter(|s| !s.contains(char::is_control))
        .ok_or(FAILED)?;
    let host = std::process::Command::new("/bin/hostname")
        .env_clear()
        .arg("-s")
        .output()
        .map_err(|_| FAILED)?;
    let host = String::from_utf8(host.stdout).map_err(|_| FAILED)?;
    let host = host.trim();
    if host.is_empty() || host.contains(char::is_control) {
        return Err(FAILED);
    }
    let command = if r.args.iter().any(|a| a.contains(char::is_control)) {
        format!("Command arguments (JSON): {}", json!(r.args))
    } else {
        format!("Command: {}", quote(r.args))
    };
    let refs = r
        .references
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut message =
        format!("Why: {reason}\nSession: {session}\nHost: {host}\n{command}\nReferences: {refs}\n");
    if !r.files.is_empty() {
        message.push_str(&format!("Env files: {}\n", quote(r.files)))
    }
    if !r.literals.is_empty() {
        message.push_str(&format!(
            "Literal names (values hidden): {}\n",
            r.literals.join(", ")
        ))
    }
    message.push_str(&format!("Directory: {cwd}"));
    let body = json!({"id":id,"title":format!("Secret approval: {session}"),"message":message,"seconds":WINDOW.as_secs()})
        .to_string();
    if body.len() > MAX_MESSAGE {
        return Err("request exceeds notification limit");
    }
    Ok(body.into_bytes())
}

fn decision(data: &Value, id: &str) -> Result<Option<bool>> {
    let map = data.get("attributes").unwrap_or(data)["decisions"]
        .as_object()
        .ok_or(INVALID)?;
    match map.get(id) {
        None => Ok(None),
        Some(v) if v == "approved" => Ok(Some(true)),
        Some(v) if v == "denied" => Ok(Some(false)),
        _ => Err(INVALID),
    }
}
enum Poll {
    Server,
    Pending,
    Decided(bool),
}
fn poll(
    cancel: impl Fn() -> bool,
    elapsed: impl Fn() -> Duration,
    mut read: impl FnMut(Duration) -> Result<Poll>,
    wait: impl Fn(Duration),
) -> Result<()> {
    let mut errors = 0;
    while elapsed() < WAIT {
        if cancel() {
            return Err("cancelled");
        }
        let left = WAIT.saturating_sub(elapsed());
        if left.is_zero() {
            break;
        }
        let result = read(left.min(EXCHANGE))?;
        if cancel() {
            return Err("cancelled");
        }
        if elapsed() >= WAIT {
            break;
        }
        match result {
            Poll::Server => {
                errors += 1;
                if errors >= 3 {
                    return Err("Home Assistant server error");
                }
            }
            Poll::Pending => errors = 0,
            Poll::Decided(true) => return Ok(()),
            Poll::Decided(false) => return Err(DENIED),
        }
        wait(INTERVAL.min(WAIT.saturating_sub(elapsed())));
    }
    Err("timed out")
}
static STOP: AtomicI32 = AtomicI32::new(0);
extern "C" fn stop(n: i32) {
    STOP.store(n, Ordering::Relaxed)
}
unsafe extern "C" {
    fn signal(sig: i32, handler: usize) -> usize;
}
/// Holds back a signal that ends the command until the question is withdrawn.
struct Signals([(Signal, usize); 3]);
impl Signals {
    fn hold() -> Self {
        const IGNORED: usize = 1;
        Self([Signal::HUP, Signal::INT, Signal::TERM].map(|sig| {
            // SAFETY: the handler only stores an atomic. Drop puts the earlier disposition back.
            let old = unsafe { signal(sig.as_raw(), stop as extern "C" fn(i32) as usize) };
            if old == IGNORED {
                // SAFETY: as above, a command started with nohup outlives its terminal.
                unsafe { signal(sig.as_raw(), IGNORED) };
            }
            (sig, old)
        }))
    }
}
impl Drop for Signals {
    fn drop(&mut self) {
        for (sig, old) in self.0 {
            // SAFETY: this is the disposition that `hold` replaced.
            unsafe { signal(sig.as_raw(), old) };
        }
        let held = STOP.swap(0, Ordering::Relaxed);
        if let Some(sig) = self.0.iter().map(|s| s.0).find(|s| s.as_raw() == held) {
            let _ = kill_process(getpid(), sig);
        }
    }
}
/// Counts the time that the computer sleeps, which `Instant` leaves out.
fn clock() -> Duration {
    #[cfg(target_os = "linux")]
    const CLOCK: ClockId = ClockId::Boottime;
    #[cfg(not(target_os = "linux"))]
    const CLOCK: ClockId = ClockId::Monotonic;
    let now = clock_gettime(CLOCK);
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}
/// A signal ends this pause, `std::thread::sleep` would go on.
fn pause(time: Duration) {
    let _ = nanosleep(&Timespec {
        tv_sec: time.as_secs() as _,
        tv_nsec: time.subsec_nanos() as _,
    });
}
// Tag failures at their source. An I/O error after sending the question can
// look identical to a failed connection, but must never trigger app access.
#[derive(Debug)]
struct Opening;
impl Resolver for Opening {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> std::result::Result<ResolvedSocketAddrs, Error> {
        DefaultResolver::default()
            .resolve(uri, config, timeout)
            .map_err(|e| match e {
                Error::Io(_) | Error::Timeout(_) => Error::HostNotFound,
                other => other,
            })
    }
}
impl Connector<()> for Opening {
    type Out = Box<dyn Transport>;
    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> std::result::Result<Option<Self::Out>, Error> {
        DefaultConnector::default()
            .connect(details, chained)
            .map_err(|e| match e {
                Error::Timeout(_) => Error::ConnectionFailed,
                Error::Io(ref io)
                    if matches!(
                        io.kind(),
                        std::io::ErrorKind::ConnectionRefused
                            | std::io::ErrorKind::HostUnreachable
                            | std::io::ErrorKind::NetworkUnreachable
                            | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    Error::ConnectionFailed
                }
                other => other,
            })
    }
}
fn agent(timeout: Duration) -> Agent {
    let config = Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build();
    Agent::with_parts(config, Opening, Opening)
}
fn reply(mut response: ureq::http::Response<ureq::Body>) -> Result<Value> {
    if !response.status().is_success() {
        return Err(FAILED);
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(tier::LIMIT)
        .read_to_vec()
        .map_err(|_| INVALID)?;
    serde_json::from_slice(&bytes).map_err(|_| INVALID)
}
pub(crate) enum Outcome {
    Approved,
    Unreachable,
}

impl Route {
    fn exchange(&self, id: &str, body: &[u8], cancel: impl Fn() -> bool) -> Result<Outcome> {
        if !safe(&self.ask_url)
            || !safe(&self.answer_url)
            || self.token.is_empty()
            || self.token.contains(char::is_control)
            || cancel()
        {
            return Err(FAILED);
        }
        // Once the POST might have reached the server, only its decision counts.
        let result = match self.post(body, EXCHANGE) {
            Ok(response) => self.wait(id, response, cancel),
            Err(Error::HostNotFound | Error::ConnectionFailed) => return Ok(Outcome::Unreachable),
            Err(_) => Err(FAILED),
        };
        if result.is_err_and(|e| e != DENIED) {
            // Nobody reads a later press, so the question leaves the phone.
            let body = json!({"id":id,"withdraw":true}).to_string();
            let _ = self.post(body.as_bytes(), WITHDRAW);
        }
        result.map(|()| Outcome::Approved)
    }
    fn post(
        &self,
        body: &[u8],
        timeout: Duration,
    ) -> std::result::Result<ureq::http::Response<ureq::Body>, Error> {
        agent(timeout)
            .post(&self.ask_url)
            .header("Content-Type", "application/json")
            .send(body)
    }
    fn wait(
        &self,
        id: &str,
        response: ureq::http::Response<ureq::Body>,
        cancel: impl Fn() -> bool,
    ) -> Result<()> {
        if reply(response)?["accepted"] != true {
            return Err(INVALID);
        }
        let start = clock();
        let minutes = WINDOW.as_secs() / 60;
        // A panic on a closed stderr would leave the question on the phone.
        let _ = writeln!(
            std::io::stderr(),
            "op: request {id} waits up to {minutes} minutes for Home Assistant approval"
        );
        poll(
            cancel,
            || clock().saturating_sub(start),
            |timeout| {
                let response = match agent(timeout)
                    .get(&self.answer_url)
                    .header("Authorization", format!("Bearer {}", self.token))
                    .call()
                {
                    Ok(response) => response,
                    Err(
                        ureq::Error::Io(_)
                        | ureq::Error::Timeout(_)
                        | ureq::Error::ConnectionFailed
                        | ureq::Error::HostNotFound,
                    ) => return Ok(Poll::Pending),
                    Err(_) => return Err(FAILED),
                };
                if response.status().is_server_error() {
                    return Ok(Poll::Server);
                }
                Ok(decision(&reply(response)?, id)?.map_or(Poll::Pending, Poll::Decided))
            },
            pause,
        )
    }
}
pub(crate) fn approve(
    r: Request<'_>,
    confirmed: &origin::Identity,
    cancel: impl Fn() -> bool,
) -> Result<()> {
    match request_with(r, Some(confirmed), cancel)? {
        Outcome::Approved => Ok(()),
        Outcome::Unreachable => Err(FAILED),
    }
}
pub(crate) fn request(r: Request<'_>, cancel: impl Fn() -> bool) -> Result<Outcome> {
    request_with(r, None, cancel)
}
fn request_with(
    r: Request<'_>,
    confirmed: Option<&origin::Identity>,
    cancel: impl Fn() -> bool,
) -> Result<Outcome> {
    if !crate::op::enabled("home_assistant") {
        return Err("home_assistant is disabled");
    }
    let session = match confirmed {
        Some(expected) => {
            let current = origin::identity()?;
            if current != *expected {
                return Err("approval origin changed");
            }
            Some(current)
        }
        None => origin::session_wait(&cancel)?,
    };
    let mut random = [0; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut random))
        .map_err(|_| FAILED)?;
    let id = format!("{:032x}", u128::from_be_bytes(random));
    let body = question(
        &r,
        session
            .as_ref()
            .map_or("Phone session", |s| s.task.as_str()),
        &id,
    )?;
    let config = tier::private(&tier::directory()?.join("home-assistant.json"))?;
    let route: Route = serde_json::from_slice(&config).map_err(|_| FAILED)?;
    let _signals = Signals::hold();
    let cancel = || STOP.load(Ordering::Relaxed) != 0 || cancel();
    let outcome = route.exchange(&id, &body, cancel)?;
    if origin::session()? != session || cancel() {
        return Err("approval origin changed");
    }
    if session.is_none() && matches!(outcome, Outcome::Unreachable) {
        return Err(FAILED);
    }
    Ok(outcome)
}
