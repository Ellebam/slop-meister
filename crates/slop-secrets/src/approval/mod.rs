pub(crate) mod origin;
#[cfg(test)]
mod tests;

use crate::tier::{self, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::Read,
    time::{Duration, Instant},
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
const WINDOW: Duration = Duration::from_secs(600);
const EXCHANGE: Duration = Duration::from_secs(5);
const INTERVAL: Duration = Duration::from_secs(2);
const MAX_MESSAGE: usize = 3800;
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
    let body = json!({"id":id,"title":format!("Secret approval: {session}"),"message":message})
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
    while elapsed() < WINDOW {
        if cancel() {
            return Err("cancelled");
        }
        let left = WINDOW.saturating_sub(elapsed());
        if left.is_zero() {
            break;
        }
        let result = read(left.min(EXCHANGE))?;
        if cancel() {
            return Err("cancelled");
        }
        if elapsed() >= WINDOW {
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
            Poll::Decided(false) => return Err("denied"),
        }
        wait(INTERVAL.min(WINDOW.saturating_sub(elapsed())));
    }
    Err("timed out")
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
        let start = Instant::now();
        // Once the POST might have reached the server, only its decision counts.
        let response = match agent(EXCHANGE)
            .post(&self.ask_url)
            .header("Content-Type", "application/json")
            .send(body)
        {
            Ok(response) => response,
            Err(Error::HostNotFound | Error::ConnectionFailed) => return Ok(Outcome::Unreachable),
            Err(_) => return Err(FAILED),
        };
        if reply(response)?["accepted"] != true {
            return Err(INVALID);
        }
        eprintln!("op: request {id} waits for Home Assistant approval");
        poll(
            cancel,
            || start.elapsed(),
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
            std::thread::sleep,
        )?;
        Ok(Outcome::Approved)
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
    let outcome = route.exchange(&id, &body, &cancel)?;
    if origin::session()? != session || cancel() {
        return Err("approval origin changed");
    }
    if session.is_none() && matches!(outcome, Outcome::Unreachable) {
        return Err(FAILED);
    }
    Ok(outcome)
}
