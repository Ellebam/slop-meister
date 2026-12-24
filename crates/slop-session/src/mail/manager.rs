use super::{id, route, send_once};
use crate::{meter::identity, workspace};
use serde_json::{Value, json};
use slop_core::api::{hosts, state};
use std::time::Duration;

/// Send one mail to the bot that manages this worker and return its receipt. An error means that
/// nothing left.
pub(crate) fn notify(
    i: &identity::Identity,
    from: &str,
    kind: &str,
    subject: &str,
    text: &str,
    limit: Duration,
) -> Result<Value, String> {
    let dir = workspace::location(&i.workspace)?;
    workspace::private(&dir)?;
    let data: Value = state::load(&dir.join("state.json")).map_err(|_| "missing saved manager")?;
    if data["worktree"] != json!(i.workspace) || data["task"] != i.task {
        return Err("invalid saved task".into());
    }
    let config = identity::home()?.join(".config/slopmeister");
    let own = hosts::own(&config.join("host")).ok();
    let address = match data["manager_run"].as_str() {
        Some(s) if !s.is_empty() => s.to_owned(),
        None if !data["manager_run"].is_null() => return Err("invalid manager".into()),
        _ => {
            let bots = hosts::read(&config.join("hosts.json"), hosts::Part::Bots)
                .map_err(|_| "unknown bots host")?;
            match bots.first() {
                Some(_) if own.is_none() => return Err("unknown local alias".into()),
                Some(host) if Some(host) != own.as_ref() => format!("{host}:bot:Dispatcher"),
                _ => "bot:Dispatcher".into(),
            }
        }
    };
    let (host, to, bot) = route(&address)?;
    if !bot || !id(from, "term_") {
        return Err("invalid manager or terminal".into());
    }
    let mut args = vec!["orchestration", "send"];
    if let Some(alias) = host {
        args.extend(["--on", alias])
    }
    args.extend([
        "--from",
        from,
        "--to",
        to,
        "--type",
        kind,
        "--subject",
        subject,
        "--body-file",
        "-",
        "--json",
        "--full",
    ]);
    let body = format!(
        "{text}\nHost: {}\nWorkspace: {}\nName: {}\nSession: {}\n",
        own.as_deref().unwrap_or("local"),
        i.workspace.display(),
        i.task,
        i.session_id
    );
    Ok(send_once(&args, None, &body, limit))
}
