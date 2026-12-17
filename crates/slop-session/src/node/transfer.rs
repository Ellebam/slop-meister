use super::*;
use crate::meter::identity::Identity;
use std::{os::unix::fs::MetadataExt, path::Path};

fn inventory(root: &Path) -> Result<BTreeMap<PathBuf, Digest>, String> {
    let bad = "incomplete launch index";
    let dir = root.join("launch-refs");
    let file = root.join("launch-index.json");
    let launches = root.join("launch");
    let missing = |p: &Path| {
        p.symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    };
    let mut workers = BTreeMap::new();
    if missing(&dir) && missing(&file) && missing(&launches) {
        return Ok(workers);
    }
    workspace::private(&dir).map_err(|_| bad)?;
    let mut index: Value = state::load(&file).map_err(|_| bad)?;
    if index["version"] != 1 {
        return Err(bad.into());
    }
    let refs = index["refs"].as_object_mut().ok_or(bad)?;
    let mut keys = std::collections::BTreeSet::new();
    for item in dir.read_dir().map_err(|_| bad)? {
        let item = item.map_err(|_| bad)?;
        let name = item.file_name().into_string().map_err(|_| bad)?;
        let digest: Digest =
            serde_json::from_value(refs.remove(&name).ok_or(bad)?).map_err(|_| bad)?;
        let record: Value = state::load(&item.path()).map_err(|_| bad)?;
        let ws = Path::new(record["workspace"].as_str().ok_or(bad)?);
        let meta = ws.symlink_metadata().map_err(|_| bad)?;
        let key = workspace::hash(ws.as_os_str().as_encoded_bytes());
        if !meta.is_dir()
            || ws.canonicalize().ok().as_deref() != Some(ws)
            || meta.uid() != rustix::process::getuid().as_raw()
            || name != format!("{key}.{}.{}.json", meta.dev(), meta.ino())
            || record
                != json!({"version":1,"workspace":ws,"dev":meta.dev(),"ino":meta.ino(),"release":digest})
            || !keys.insert(key)
        {
            return Err(bad.into());
        }
        workers.insert(ws.to_owned(), digest);
    }
    if !refs.is_empty() {
        return Err(bad.into());
    }
    if !missing(&launches) {
        workspace::private(&launches)?;
        for item in launches.read_dir().map_err(|_| bad)? {
            let path = item.map_err(|_| bad)?.path();
            if !path
                .file_stem()
                .and_then(|v| v.to_str())
                .is_some_and(|k| keys.contains(k))
                || !matches!(
                    path.extension().and_then(|v| v.to_str()),
                    Some("json" | "stopped")
                )
            {
                return Err(bad.into());
            }
        }
    }
    Ok(workers)
}

pub(crate) fn retired(ws: &Path) -> bool {
    let Ok(paths) = workspace::home() else {
        return false;
    };
    let root = paths.state();
    if workspace::private(&root).is_err() || !root.join("launch-index.json").is_file() {
        return false;
    }
    let Ok(_lock) = Lock::acquire(&root.join("launch-index.lock")) else {
        return false;
    };
    ws.parent()
        .is_some_and(|p| p.canonicalize().as_deref().ok() == Some(p))
        && ws
            .symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        && inventory(&root).is_ok_and(|workers| !workers.contains_key(ws))
}

pub(super) fn reconciled(root: &Path, t: &Transfer) -> Result<(), String> {
    for (ws, release) in inventory(root)? {
        let config = workspace::location(&ws)?;
        let mut saved: Value =
            state::load(&config.join("state.json")).map_err(|_| "unresolved launch state")?;
        if !saved["plot"].is_string() {
            return Err("unknown plot".into());
        }
        if saved["plot"] != t.plot {
            continue;
        }
        let i = Identity::read(&ws)?;
        if saved != workspace::verify(&ws)?
            || saved["task"] != i.task
            || saved["tool"] != i.tool
            || saved["release"] != release.as_str()
            || !saved["proof_owner"].is_null()
        {
            return Err("unconfirmed worker scope".into());
        }
        i.checked_run()?;
        let receipt = config.join("issue.json");
        if receipt.try_exists().map_err(|_| "unknown claim")? || receipt.is_symlink() {
            let mut r: Value = state::load(&receipt).map_err(|_| "unsafe claim")?;
            if r["phase"] != "claimed"
                || r["workspace"] != json!(ws)
                || r["plot"] != t.plot
                || r["delivery"]["session"] != i.session_id
            {
                return Err("unresolved claim".into());
            }
            r["owner"] = json!(t);
            state::save(&receipt, &r).map_err(|_| "cannot hold claim")?;
        }
        saved["owner"] = json!(t);
        state::save(&config.join("state.json"), &saved).map_err(|_| "cannot hold launch")?;
    }
    Ok(())
}

// An isolated primary missed the hold. It may catch up only while drained and
// only from a transfer all surviving hosts recorded before the successor drained.
fn catch_up(node: &Node, plot: &str, local: &Roster) -> Result<(), String> {
    if local
        .plots
        .get(plot)
        .is_some_and(|p| !p.returning || local.active.get(plot) != Some(&0))
    {
        return Ok(());
    }
    if local.drained.is_none() {
        return Err("returning node must drain first".into());
    }
    let mut agreed = None;
    let mut stopped = false;
    for host in node.hosts.iter().filter(|h| **h != node.local) {
        let mut status = node.call(host, "status", None)?;
        let recorded = status.plots.remove(plot).ok_or("no temporary owner")?;
        node.validate(&recorded)?;
        if recorded.plot != plot
            || recorded.from != node.primary
            || recorded.returning
            || agreed.as_ref().is_some_and(|t| t != &recorded)
        {
            return Err("conflicting transfer records".into());
        }
        if recorded.to == *host {
            stopped = status.drained.is_some() && status.active.get(plot) == Some(&0);
        }
        agreed = Some(recorded);
    }
    if !stopped {
        return Err("former owner has not drained".into());
    }
    node.local("drain", agreed)?;
    Ok(())
}

pub(super) fn run(node: &Node, op: &str, m: &ArgMatches) -> Result<Value, String> {
    let plot = m.get_one::<String>("plot").ok_or("missing plot")?;
    let returning = op == "handback";
    let bot = crate::clients::orca(&["bot", "chats", "--environment", "local", "--all"])?;
    let manager = format!("bot:{}", bot["bot"].as_str().ok_or("unknown successor")?);
    crate::launch::watch::owner(&manager)?;
    if returning {
        if node.local != node.primary {
            return Err("handback must run on the original node".into());
        }
        catch_up(node, plot, &read(&node.root)?)?;
    }
    let local = read(&node.root)?;
    let prior = local.plots.get(plot);
    let from = if returning {
        prior
            .map(|p| if p.returning { &p.from } else { &p.to })
            .ok_or("no temporary owner")?
    } else {
        m.get_one::<String>("from").ok_or("missing former owner")?
    };
    let generation = match prior {
        Some(p) if p.to == node.local && p.from == *from && p.returning == returning => {
            p.generation
        }
        Some(p) => p.generation.checked_add(1).ok_or("invalid generation")?,
        None => 1,
    };
    let t = Transfer {
        plot: plot.clone(),
        from: from.clone(),
        to: node.local.clone(),
        manager,
        generation,
        returning,
    };
    node.validate(&t)?;
    if t.from == t.to || t.returning != (t.to == node.primary) {
        return Err("invalid successor".into());
    }
    let committed = local.returned(&t);
    let attested = if returning {
        None
    } else {
        m.get_one::<String>("attested")
    };
    if let Some(statement) = attested {
        let expected = format!(
            "{from} cannot act or restart for {plot}. Successor is {}.",
            node.local
        );
        if statement != &expected {
            return Err(format!(
                "isolation statement must name the fence and successor: {expected}"
            ));
        }
    } else if !committed {
        let former = node.call(from, "status", None)?;
        if former.drained.is_none() || former.active.get(plot).is_some_and(|g| *g > 0) {
            return Err("former owner has not drained".into());
        }
    }
    let hosts = node
        .hosts
        .iter()
        .filter(|h| attested.is_none() || *h != from)
        .map(String::as_str)
        .collect::<Vec<_>>();
    let mut finish = false;
    let mut confirmed = vec![];
    // A fresh handback can also restore earlier returns fenced by this drain.
    // Replaying an already committed handback must never restore a later drain.
    let earlier: Vec<_> = local
        .plots
        .values()
        .filter(|p| {
            returning
                && !committed
                && p.returning
                && p.plot != t.plot
                && local.active.get(&p.plot) == Some(&0)
        })
        .collect();
    for p in &earlier {
        node.validate(p)?;
        if p.to != node.primary || p.from == p.to {
            return Err("invalid prior return".into());
        }
    }
    for host in &hosts {
        let held = if committed {
            node.call(host, "status", None)?
        } else {
            node.call(host, "drain", Some(&t))?
        };
        if held.plots.get(plot) != Some(&t)
            || committed && *host == node.local && !held.returned(&t)
            || earlier.iter().any(|p| {
                held.plots.get(&p.plot) != Some(*p)
                    || held.active.get(&p.plot).is_some_and(|g| *g != 0)
            })
        {
            return Err("owner comparison failed".into());
        }
        finish |= held.awaiting_return(&t, host);
        confirmed.push(*host);
    }
    if !committed {
        let _guard = lock(&node.root)?;
        let mut roster = read(&node.root)?;
        let _index =
            Lock::acquire(&node.root.join("launch-index.lock")).map_err(|_| "launch index busy")?;
        reconciled(&node.root, &t)?;
        for p in earlier {
            if roster.plots.get(&p.plot) != Some(p) || roster.active.get(&p.plot) != Some(&0) {
                return Err("prior return changed".into());
            }
            reconciled(&node.root, p)?;
            roster.active.insert(p.plot.clone(), p.generation);
        }
        roster.commit(&t, &hosts, &confirmed)?;
        write(&node.root, &roster)?;
    }
    if finish {
        let former = node
            .call(from, "drain", Some(&t))
            .map_err(|e| format!("handback committed, check former node drain: {e}"))?;
        if former.plots.get(plot) != Some(&t) {
            return Err("owner comparison failed".into());
        }
    }
    Ok(json!({"owner":t,"confirmed":confirmed,"isolated":attested.is_some()}))
}
