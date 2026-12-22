use crate::{
    api::Renderer,
    launch::{self, Options},
    workspace,
};
use serde_json::{Value, json};
use slop_core::api::{
    config::Config,
    envelope::{Error, Operation, Reply, Request},
    hosts::{self, Part},
};
use std::{os::unix::fs::MetadataExt, path::Path};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    host: String,
    options: Options,
    input: String,
    manager: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Claims {
    host: String,
    action: String,
    fields: std::collections::BTreeMap<String, String>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Slots {
    host: String,
    action: String,
    args: Vec<String>,
    slot: Option<String>,
    force: bool,
}
fn path(raw: &str) -> Result<String, Error> {
    let value = if let Some(part) = raw.strip_prefix("~/") {
        Path::new(&std::env::var_os("HOME").ok_or(Error::InvalidRequest)?).join(part)
    } else {
        raw.into()
    };
    if !value.is_absolute()
        || raw.chars().any(char::is_control)
        || raw.split('/').any(|p| p == "..")
    {
        return Err(Error::InvalidRequest);
    }
    value
        .into_os_string()
        .into_string()
        .map_err(|_| Error::InvalidRequest)
}
fn check(host: &str, feature: &str) -> Result<(), Error> {
    let paths = workspace::home().map_err(|_| Error::InvalidRequest)?;
    let dir = paths.config();
    let uid = rustix::process::getuid().as_raw();
    if !dir
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o022 == 0)
        || hosts::own(&dir.join("host")).as_deref().ok() != Some(host)
        || !hosts::read(&dir.join("hosts.json"), Part::AgentHosts)
            .is_ok_and(|v| v.iter().any(|name| name == host))
    {
        return Err(Error::InvalidRequest);
    }
    let config = Config::load(&paths, []).map_err(|_| Error::Unavailable)?;
    if config.get("features.core").and_then(|v| v.as_bool()) != Some(true)
        || config
            .get(&format!("features.{feature}"))
            .and_then(|v| v.as_bool())
            != Some(true)
    {
        return Err(Error::Unavailable);
    }
    Ok(())
}

enum Refusal {
    Protocol(Error),
    Launch(String),
}

const BAD: Refusal = Refusal::Protocol(Error::InvalidRequest);

// The caller holds this account's SSH key, so a launch reason exposes nothing it cannot read.
fn refused(reason: String) -> Refusal {
    Refusal::Launch(format!("{}{reason}", super::REFUSED))
}

fn invalid(field: &str) -> Refusal {
    refused(format!("invalid request: {field}"))
}

/// Name the field that does not parse. Most parser messages repeat the value, so they stay here.
fn bad_field(payload: &Value, error: &serde_json::Error) -> Refusal {
    let text = error.to_string();
    if text.starts_with("unknown field") || text.starts_with("missing field") {
        return invalid(text.split(", ").next().unwrap_or(&text));
    }
    for root in ["/options", ""] {
        let fields = payload.pointer(root).and_then(Value::as_object);
        for key in fields.into_iter().flat_map(|f| f.keys()) {
            let mut rest = payload.clone();
            rest.pointer_mut(root)
                .and_then(Value::as_object_mut)
                .and_then(|f| f.remove(key));
            // The message only changes when the field that caused it is gone.
            if serde_json::from_value::<Start>(rest)
                .map_or_else(|e| e.to_string() != text, |_| true)
            {
                return invalid(&format!("{key} has the wrong type"));
            }
        }
    }
    invalid("a field has the wrong type")
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self::Protocol(error)
    }
}

fn execute(request: &Request, render: Renderer) -> Result<Value, Refusal> {
    let payload = request.payload();
    match request.op() {
        Operation::Node | Operation::WorkerStatus => {
            check(payload["host"].as_str().ok_or(BAD)?, "core")?;
            if request.op() == Operation::Node {
                crate::node::remote(payload)
            } else {
                crate::worker::status::remote(payload)
            }
            .map_err(|_| BAD)
        }
        Operation::Preflight => {
            let host = payload["host"].as_str().ok_or(BAD)?;
            if payload.as_object().unwrap().len() != 1 {
                return Err(BAD);
            }
            check(host, "core")?;
            Ok(json!({"host":host,"ready":true}))
        }
        Operation::Claims => {
            let Claims {
                host,
                action,
                mut fields,
            } = serde_json::from_value(payload.clone()).map_err(|_| BAD)?;
            check(&host, "github")?;
            let key = if action == "backlog" {
                "repo"
            } else {
                "workspace"
            };
            let arg = fields.get_mut(key).ok_or(BAD)?;
            *arg = path(arg)?;
            crate::claims::execute(&action, &fields).map_err(|_| {
                if matches!(action.as_str(), "close" | "reconcile" | "release") {
                    Error::UncertainMutation.into()
                } else {
                    BAD
                }
            })
        }
        Operation::Slots if payload.get("action").is_some() => {
            let Slots {
                host,
                action,
                mut args,
                slot,
                force,
            } = serde_json::from_value(payload.clone()).map_err(|_| BAD)?;
            check(&host, "slots")?;
            if let Some(repo) = args.first_mut() {
                *repo = path(repo)?;
            }
            let args = args.iter().map(String::as_str).collect::<Vec<_>>();
            crate::slots::execute(&action, &args, slot.as_deref(), force, render).map_err(|_| {
                if action == "down" {
                    Error::UncertainMutation.into()
                } else {
                    BAD
                }
            })
        }
        Operation::Launch | Operation::Slots => {
            let Start {
                host,
                options,
                input,
                manager,
            } = serde_json::from_value(payload.clone()).map_err(|e| bad_field(payload, &e))?;
            options.validate().map_err(refused)?;
            // Older senders expect Codex when the tool is omitted. They only understand the short code.
            if !options.has("tool") && !options.reuse() {
                return Err(BAD);
            }
            if options.slot != (request.op() == Operation::Slots) {
                return Err(invalid("slot does not match the operation"));
            }
            for flag in ["host", "proof-for", "abandon"] {
                if options.has(flag) {
                    return Err(invalid(&format!("--{flag} is not available remotely")));
                }
            }
            if options
                .repo
                .iter()
                .chain(options.all("repository"))
                .chain(options.all("push-branch").iter().step_by(2))
                .any(|r| {
                    !Path::new(r).is_absolute() && !r.starts_with("~/")
                        || r.split('/').any(|p| p == "..")
                })
            {
                return Err(invalid(
                    "repository needs an absolute or ~/ path on the remote host",
                ));
            }
            let check = |feature| {
                check(&host, feature).map_err(|e| match e {
                    Error::InvalidRequest => invalid("host is not set up under this name"),
                    e => e.into(),
                })
            };
            check("orca")?;
            if options.slot {
                check("slots")?
            }
            if options.has("issue") || options.has("issue-id") {
                check("github")?
            }
            let route_error = || invalid("--managed-by does not match a known manager host");
            match (options.get("managed-by"), manager.as_deref()) {
                (None, None) => (),
                (Some(local), Some(route)) => {
                    let (sender, bot) = route.split_once(':').ok_or_else(route_error)?;
                    let inventory = workspace::home()
                        .map_err(refused)?
                        .config()
                        .join("hosts.json");
                    if local != bot
                        || sender == host
                        || !slop_core::api::validate::is_bot(bot)
                        || !hosts::read(&inventory, Part::Bots)
                            .is_ok_and(|v| v.iter().any(|s| s == sender))
                    {
                        return Err(route_error());
                    }
                }
                _ => return Err(route_error()),
            }
            let mut written = None;
            let result = launch::execute(
                &options,
                render,
                Some(&input),
                manager.as_deref(),
                &mut written,
            );
            result.map_err(|reason| match (reason.as_str(), written) {
                (launch::WORKSPACE_EXISTS, _) => Refusal::Launch("workspace_exists".into()),
                (crate::claims::ALREADY_CLAIMED, _) => {
                    Refusal::Launch("issue_already_claimed".into())
                }
                (_, None) => refused(reason),
                (_, Some(ws)) => {
                    let state = if crate::clients::strip_retry_marker(&reason).is_some() {
                        String::new()
                    } else {
                        format!("; exists: {}", crate::clients::describe_existing(&ws, ""))
                    };
                    Refusal::Launch(format!("{}{reason}{state}", super::PARTIAL))
                }
            })
        }
        _ => Err(Error::Unavailable.into()),
    }
}

pub(crate) fn handle(request: &Request, render: Renderer) -> Result<Reply, String> {
    match execute(request, render) {
        Ok(value) => Ok(Reply::success(request, value)),
        Err(Refusal::Protocol(error)) => Ok(Reply::refused(request, error)),
        Err(Refusal::Launch(reason)) => Err(reason),
    }
}
