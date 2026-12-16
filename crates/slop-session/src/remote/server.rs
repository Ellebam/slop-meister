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

fn execute(request: &Request, render: Renderer) -> Result<Value, Error> {
    let bad = Error::InvalidRequest;
    let payload = request.payload();
    match request.op() {
        Operation::Preflight => {
            let host = payload["host"].as_str().ok_or(bad)?;
            if payload.as_object().unwrap().len() != 1 {
                return Err(bad);
            }
            check(host, "core")?;
            Ok(json!({"host":host,"ready":true}))
        }
        Operation::Claims => {
            let Claims {
                host,
                action,
                mut fields,
            } = serde_json::from_value(payload.clone()).map_err(|_| bad)?;
            check(&host, "github")?;
            let key = if action == "backlog" {
                "repo"
            } else {
                "workspace"
            };
            let arg = fields.get_mut(key).ok_or(bad)?;
            *arg = path(arg)?;
            crate::claims::execute(&action, &fields).map_err(|_| {
                if matches!(action.as_str(), "close" | "reconcile" | "release") {
                    Error::UncertainMutation
                } else {
                    bad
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
            } = serde_json::from_value(payload.clone()).map_err(|_| bad)?;
            check(&host, "slots")?;
            if let Some(repo) = args.first_mut() {
                *repo = path(repo)?;
            }
            let args = args.iter().map(String::as_str).collect::<Vec<_>>();
            crate::slots::execute(&action, &args, slot.as_deref(), force, render).map_err(|_| {
                if action == "down" {
                    Error::UncertainMutation
                } else {
                    bad
                }
            })
        }
        Operation::Launch | Operation::Slots => {
            let Start {
                host,
                options,
                input,
                manager,
            } = serde_json::from_value(payload.clone()).map_err(|_| bad)?;
            options.validate().map_err(|_| bad)?;
            if options.has("host")
                || options.slot != (request.op() == Operation::Slots)
                || options.has("proof-for")
                || options.has("abandon")
                || options
                    .repo
                    .iter()
                    .chain(options.all("repository"))
                    .chain(options.all("push-branch").iter().step_by(2))
                    .any(|r| {
                        !Path::new(r).is_absolute() && !r.starts_with("~/")
                            || r.split('/').any(|p| p == "..")
                    })
            {
                return Err(bad);
            }
            check(&host, "orca")?;
            if options.slot {
                check(&host, "slots")?
            }
            if options.has("issue") || options.has("issue-id") {
                check(&host, "github")?
            }
            match (options.get("managed-by"), manager.as_deref()) {
                (None, None) => (),
                (Some(local), Some(route)) => {
                    let (sender, bot) = route.split_once(':').ok_or(bad)?;
                    let inventory = workspace::home()
                        .map_err(|_| bad)?
                        .config()
                        .join("hosts.json");
                    if local != bot
                        || sender == host
                        || !regex::Regex::new("^bot:[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$")
                            .unwrap()
                            .is_match(bot)
                        || !hosts::read(&inventory, Part::Bots)
                            .is_ok_and(|v| v.iter().any(|s| s == sender))
                    {
                        return Err(bad);
                    }
                }
                _ => return Err(bad),
            }
            launch::execute(&options, render, Some(&input), manager.as_deref()).map_err(|reason| {
                if reason == launch::WORKSPACE_EXISTS {
                    bad
                } else if !options.has("preflight") {
                    Error::UncertainMutation
                } else if reason.contains(" tool ") && reason.ends_with(" unavailable") {
                    Error::Unavailable
                } else {
                    bad
                }
            })
        }
        _ => Err(Error::Unavailable),
    }
}

pub(crate) fn handle(request: &Request, render: Renderer) -> Reply {
    match execute(request, render) {
        Ok(value) => Reply::success(request, value),
        Err(error) => Reply::refused(request, error),
    }
}
