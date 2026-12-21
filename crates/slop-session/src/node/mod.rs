use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["node", "status"],
        flags: &[("host", 1)],
    },
    Command {
        path: &["node", "drain"],
        flags: &[("host", 1)],
    },
    Command {
        path: &["node", "takeover"],
        flags: &[("plot", 1), ("from", 1), ("attested", 1)],
    },
    Command {
        path: &["node", "handback"],
        flags: &[("plot", 1)],
    },
];

#[cfg(test)]
mod tests;

mod transfer;
use crate::{plots, workspace};
use clap::ArgMatches;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slop_core::api::{
    hosts::{self, Part},
    lock::Lock,
    release::Digest,
    state,
};
use std::{
    collections::BTreeMap,
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

const ROSTER_WAIT: Duration = Duration::from_secs(5);
const ROSTER_POLL: Duration = Duration::from_millis(50);
pub(crate) use transfer::retired;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Transfer {
    plot: String,
    from: String,
    to: String,
    manager: String,
    generation: u64,
    returning: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Roster {
    drained: Option<String>,
    plots: BTreeMap<String, Transfer>,
    active: BTreeMap<String, u64>,
}
impl Roster {
    fn drain(&mut self, release: String) {
        self.drained = Some(release);
        // Fence even unfinished returns. A retry must never lift a newer drain.
        for plot in self.plots.keys() {
            self.active.insert(plot.clone(), 0);
        }
    }
    fn hold(&mut self, change: &Transfer, primary: &str, local: &str) -> Result<(), String> {
        if self.plots.get(&change.plot) == Some(change) {
            return Ok(());
        }
        let (old, generation) = self
            .plots
            .get(&change.plot)
            .map_or((primary, 0), |p| (&p.to, p.generation));
        if old != change.from
            || change.from == change.to
            || change.returning != (change.to == primary)
            || generation.checked_add(1) != Some(change.generation)
            || old == local
                && (self.drained.is_none() || self.active.get(&change.plot).is_some_and(|g| *g > 0))
        {
            return Err("unconfirmed drain or stale former owner".into());
        }
        self.active.remove(&change.plot);
        self.plots.insert(change.plot.clone(), change.clone());
        Ok(())
    }
    fn commit(
        &mut self,
        change: &Transfer,
        hosts: &[&str],
        confirmed: &[&str],
    ) -> Result<(), String> {
        if self.plots.get(&change.plot) != Some(change)
            || self.active.get(&change.plot) == Some(&0)
            || hosts.is_empty()
            || hosts != confirmed
        {
            return Err("incomplete handoff, dispatch remains held".into());
        }
        self.active.insert(change.plot.clone(), change.generation);
        if change.returning && self.plots.values().all(|p| self.returned(p)) {
            self.drained = None;
        }
        Ok(())
    }
    fn returned(&self, t: &Transfer) -> bool {
        t.returning
            && self.plots.get(&t.plot) == Some(t)
            && self.active.get(&t.plot) == Some(&t.generation)
    }
    fn awaiting_return(&self, t: &Transfer, local: &str) -> bool {
        self.drained.is_some()
            && t.returning
            && t.from == local
            && self.plots.get(&t.plot) == Some(t)
            && !self.active.contains_key(&t.plot)
    }
    fn allows(&self, plot: &str, local: &str, manager: Option<&str>, verified: bool) -> bool {
        let Some(p) = self.plots.get(plot) else {
            return self.drained.is_none();
        };
        if p.to == local {
            return self.active.get(plot) == Some(&p.generation)
                && manager == Some(p.manager.as_str());
        }
        self.drained.is_none()
            && verified
            && manager == Some(format!("{}:{}", p.to, p.manager).as_str())
    }
}

struct Node {
    root: PathBuf,
    local: String,
    primary: String,
    hosts: Vec<String>,
}
impl Node {
    fn load() -> Result<Self, String> {
        let paths = workspace::home()?;
        let dir = paths.config();
        let file = dir.join("hosts.json");
        let mut hosts = hosts::read(&file, Part::AgentHosts).map_err(|_| "invalid worker hosts")?;
        let local = hosts::own(&dir.join("host")).map_err(|_| "unknown local alias")?;
        let primary = hosts::read(&file, Part::Bots)
            .map_err(|_| "invalid bots host")?
            .pop()
            .ok_or("missing bots host")?;
        if !hosts.contains(&local) || !hosts.contains(&primary) {
            return Err("incomplete host inventory".into());
        }
        hosts.sort();
        Ok(Self {
            root: paths.state(),
            local,
            primary,
            hosts,
        })
    }
    fn validate(&self, t: &Transfer) -> Result<(), String> {
        if !self.hosts.contains(&t.from)
            || !self.hosts.contains(&t.to)
            || !plots::name(&t.plot)
            || t.plot.len() > 64
            || !matches!(crate::mail::route(&t.manager), Ok((None, _, true)))
            || t.generation == 0
        {
            return Err("invalid transfer scope".into());
        }
        Ok(())
    }
    fn local(&self, op: &str, hold: Option<Transfer>) -> Result<Value, String> {
        let _lock = (op == "drain").then(|| lock(&self.root)).transpose()?;
        let mut roster = read(&self.root)?;
        if op == "drain" {
            if let Some(t) = hold {
                self.validate(&t)?;
                let awaiting = roster.awaiting_return(&t, &self.local);
                roster.hold(&t, &self.primary, &self.local)?;
                write(&self.root, &roster)?;
                {
                    let _index = Lock::acquire(&self.root.join("launch-index.lock"))
                        .map_err(|_| "launch index busy")?;
                    transfer::reconciled(&self.root, &t)?;
                }
                if awaiting && !roster.plots.values().any(|p| p.to == self.local) {
                    // A repeated hold alone cannot prove that the primary committed.
                    let primary = self.call(&self.primary, "status", None)?;
                    if roster
                        .plots
                        .values()
                        .filter(|p| roster.awaiting_return(p, &self.local))
                        .all(|p| primary.returned(p))
                    {
                        roster.drained = None;
                    }
                }
            } else {
                let pin = crate::launch::pin::Pin::select(None)?;
                roster.drain(pin.release.as_str().into());
            }
            write(&self.root, &roster)?;
        } else if op != "status" || hold.is_some() {
            return Err("unsupported node operation".into());
        }
        Ok(json!({"host":self.local,"primary":self.primary,"hosts":self.hosts,"roster":roster}))
    }
    fn call(&self, host: &str, op: &str, hold: Option<&Transfer>) -> Result<Roster, String> {
        if !self.hosts.iter().any(|s| s == host) {
            return Err("unknown alias".into());
        }
        let r = if host == self.local {
            self.local(op, hold.cloned())?
        } else {
            crate::remote::request(
                host,
                slop_core::api::envelope::Operation::Node,
                json!({"host":host,"op":op,"hold":hold}),
                op == "drain",
            )?
        };
        if r["host"] != host || r["primary"] != self.primary || r["hosts"] != json!(self.hosts) {
            return Err("node inventory disagreement".into());
        }
        let roster: Roster =
            serde_json::from_value(r["roster"].clone()).map_err(|_| "invalid node status")?;
        if let Some(d) = &roster.drained {
            Digest::try_from(d.clone())?;
        }
        Ok(roster)
    }
}
fn lock(root: &std::path::Path) -> Result<Lock, String> {
    crate::launch::pin::ensure(root)?;
    Lock::acquire(&root.join("roster.lock")).map_err(|_| "owner roster busy or unsafe".into())
}
fn lock_shared_within(root: &std::path::Path, wait: Duration) -> Result<Lock, String> {
    crate::launch::pin::ensure(root)?;
    let path = root.join("roster.lock");
    let deadline = Instant::now() + wait;
    loop {
        match Lock::acquire_shared(&path) {
            Ok(guard) => return Ok(guard),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let now = Instant::now();
                if now >= deadline {
                    return Err("owner roster busy or unsafe".into());
                }
                let sleep = ROSTER_POLL.min(deadline.saturating_duration_since(now));
                if !sleep.is_zero() {
                    std::thread::sleep(sleep);
                }
            }
            Err(_) => return Err("owner roster busy or unsafe".into()),
        }
    }
}
pub(crate) fn lock_shared() -> Result<Lock, String> {
    lock_shared_within(&workspace::home()?.state(), ROSTER_WAIT)
}
fn read(root: &std::path::Path) -> Result<Roster, String> {
    let file = root.join("roster.json");
    match state::load(&file) {
        Ok(r) => Ok(r),
        Err(e) if e.kind() == io::ErrorKind::NotFound && !file.is_symlink() => {
            Ok(Roster::default())
        }
        _ => Err("owner roster unavailable".into()),
    }
}
fn write(root: &std::path::Path, r: &Roster) -> Result<(), String> {
    state::save(&root.join("roster.json"), r).map_err(|_| "cannot persist owner roster".into())
}

pub(crate) fn guard(plot: &str, manager: Option<&str>) -> Result<Lock, String> {
    let guard = lock_shared()?;
    check(plot, manager)?;
    Ok(guard)
}

pub(crate) fn check(plot: &str, manager: Option<&str>) -> Result<(), String> {
    let roster = read(&workspace::home()?.state())?;
    if let Some(t) = roster.plots.get(plot) {
        if t.plot != plot {
            return Err("owner roster plot mismatch".into());
        }
        let node = Node::load()?;
        node.validate(t)?;
        let remote = if t.to == node.local {
            false
        } else {
            let owner = node.call(&t.to, "status", None)?;
            owner.plots.get(plot) == Some(t) && owner.active.get(plot) == Some(&t.generation)
        };
        if t.to == node.local && crate::launch::watch::owner(&t.manager).is_err() {
            return Err("unconfirmed managing chat".into());
        }
        if !roster.allows(plot, &node.local, manager, remote) {
            return Err("plot owner held or changed".into());
        }
    } else if roster.drained.is_some() {
        return Err("node drained".into());
    }
    Ok(())
}

pub(crate) fn remote(payload: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        host: String,
        op: String,
        hold: Option<Transfer>,
    }
    let req: Request =
        serde_json::from_value(payload.clone()).map_err(|_| "invalid node payload")?;
    let node = Node::load()?;
    if req.host != node.local {
        return Err("wrong node".into());
    }
    node.local(&req.op, req.hold)
}

pub(crate) fn run(op: &str, m: &ArgMatches) -> Result<Value, String> {
    let node = Node::load()?;
    if matches!(op, "status" | "drain") {
        let host = m.get_one::<String>("host").unwrap_or(&node.local);
        let roster = node.call(host, op, None)?;
        return Ok(json!({"host":host,"drained":roster.drained.is_some(),"roster":roster}));
    }
    transfer::run(&node, op, m)
}
