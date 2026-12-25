use super::{BTreeMap, MINUTE, Operation, Value, json, now, observe_in, stamp, valid};
pub(super) fn status(host: &str) -> Result<Value, String> {
    let target = if super::is_local_host(host) {
        "local"
    } else {
        host
    };
    let mut read = None;
    let mut occupants = || {
        if read.is_none() {
            read = Some(crate::workspace::occupants_rows()?);
        }
        read.clone().ok_or_else(String::new)
    };
    let config = if target == "local" {
        crate::account::sessions_in(&mut occupants)
    } else {
        crate::remote::request(
            target,
            Operation::WorkerStatus,
            json!({"host":target,"account":true}),
            false,
        )
    }
    .unwrap_or_default();
    let mut launch = BTreeMap::new();
    for row in config["sessions"].as_array().into_iter().flatten() {
        if let Some(path) = row["workspace"].as_str().filter(|s| valid(s)) {
            let state = row["launchConfiguration"]
                .as_str()
                .filter(|s| matches!(*s, "healthy" | "needs-redispatch"))
                .unwrap_or("unknown");
            if launch.insert(path, state).is_some() {
                launch.insert(path, "unknown");
            }
        }
    }
    let (mut rows, scope) = observe_in(target, None, &mut occupants)?;
    let mut counts = BTreeMap::new();
    for row in &rows {
        *counts
            .entry(row["workspace"].as_str().unwrap().to_owned())
            .or_insert(0) += 1;
    }
    let missing = launch
        .iter()
        .filter_map(|(p, s)| (*s == "needs-redispatch" && !counts.contains_key(*p)).then_some(p))
        .collect::<Vec<_>>();
    let t = now();
    for r in &mut rows {
        let ws = r["workspace"].as_str().unwrap();
        if counts[ws] == 1
            && let Some(s) = launch.get(ws)
        {
            r["launchConfiguration"] = (*s).into()
        }
        let latest = ["notesAt", "workAt", "responseAt"]
            .iter()
            .filter_map(|k| stamp(&r[k], t))
            .max();
        r["progressMinutes"] = latest.map(|s| (t - s) / MINUTE).into();
        for key in ["notesAt", "workAt"] {
            if r.get(key).is_none() {
                r[key] = Value::Null
            }
        }
        if let Some(cmd) = r["runningCommand"].as_object_mut() {
            cmd.remove("cpuPids");
        } else {
            r["runningCommand"] = Value::Null
        }
        for key in [
            "removed",
            "waitAt",
            "response",
            "owner",
            "waiting",
            "waitingOn",
            "ci",
            "task",
            "turnEnded",
            "answered",
            "signedOut",
        ] {
            r.as_object_mut().unwrap().remove(key);
        }
    }
    Ok(json!({"host":host,"hostScope":scope,"workers":rows,"launchConfigurationMissing":missing}))
}
pub(super) fn replacement(
    host: &str,
    path: &str,
    session: &str,
    run: &str,
) -> Result<bool, String> {
    let (_, reply) = ask(host, path, session, run, "rejoin")?;
    Ok(reply == json!({"confirmed":session}))
}

/// Where mail reaches this worker of the manager `run`, as the arguments of an Orca send.
pub(super) fn mailbox(
    host: &str,
    path: &str,
    session: &str,
    run: &str,
) -> Result<Vec<String>, String> {
    let (target, reply) = ask(host, path, session, run, "mailbox")?;
    let part = |key: &str, prefix: &str| {
        let value = reply[key].as_str();
        let value = value.filter(|s| crate::mail::id(s, prefix));
        value.ok_or("unconfirmed worker address")
    };
    // Orca takes a Run only on its own host.
    Ok(if target == "local" {
        vec!["--to".into(), format!("run:{}", part("run", "run_")?)]
    } else {
        let terminal = part("terminal", "term_")?;
        ["--on", target, "--to", terminal].map(String::from).into()
    })
}

fn ask<'a>(
    host: &'a str,
    path: &str,
    session: &str,
    run: &str,
    kind: &str,
) -> Result<(&'a str, Value), String> {
    let target = if super::is_local_host(host) {
        "local"
    } else {
        host
    };
    let manager = if target == "local" {
        run.to_owned()
    } else {
        let alias = slop_core::api::hosts::own(&crate::workspace::home()?.config().join("host"))
            .map_err(|_| "unknown manager host")?;
        format!("{alias}:{run}")
    };
    let request =
        json!({"host":target,kind:{"workspace":path,"session":session,"manager":manager}});
    let reply = if target == "local" {
        remote(&request)?
    } else {
        crate::remote::request(target, Operation::WorkerStatus, request, false)?
    };
    Ok((target, reply))
}

pub(crate) fn remote(payload: &Value) -> Result<Value, String> {
    if payload.as_object().is_none_or(|o| o.len() != 2) {
        return Err("invalid worker request".into());
    }
    if let Some(paths) = payload["paths"].as_array() {
        let paths = paths
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()
            .ok_or("invalid paths")?;
        super::local(&paths)
    } else if payload["account"] == true {
        crate::account::sessions()
    } else if let Some(path) = payload["measure"].as_str() {
        super::measure("local", path)
    } else if let Some(rejoin) = payload.get("rejoin").or_else(|| payload.get("mailbox")) {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Rejoin {
            workspace: String,
            session: String,
            manager: String,
        }
        let Rejoin {
            workspace,
            session,
            manager,
        } = serde_json::from_value(rejoin.clone()).map_err(|_| "invalid rejoin")?;
        if !valid(&workspace) || session.is_empty() || manager.is_empty() {
            return Err("invalid rejoin".into());
        }
        let ws = std::path::Path::new(&workspace);
        let id = crate::meter::identity::Identity::read(ws)?;
        let saved = crate::workspace::verify(ws)?;
        if saved["run"] != "worker"
            || saved["manager_run"] != manager
            || saved["task"] != id.task
            || saved["tool"] != id.tool
        {
            return Err("worker manager or identity changed".into());
        }
        let (run, terminal) = id.bound()?;
        let inventory = super::inventory("local")?;
        let agent = crate::redispatch::live(&inventory, &workspace, &id.tool, &session, false)?;
        if crate::redispatch::tool(agent) != id.tool {
            return Err("worker tool changed".into());
        }
        Ok(if payload.get("mailbox").is_some() {
            json!({"run":run,"terminal":terminal})
        } else {
            json!({"confirmed":session})
        })
    } else if let Some(push) = payload.get("push") {
        let probe: crate::mail::push::Probe =
            serde_json::from_value(push.clone()).map_err(|_| "invalid push check")?;
        let ws = std::path::Path::new(push["workspace"].as_str().ok_or("missing workspace")?);
        crate::workspace::verify(ws)?;
        probe.local().map_err(String::from)
    } else {
        Err("unknown worker request".into())
    }
}
