use super::Config;
use crate::receive::{
    fresh,
    platform::aged,
    read,
    snapshot::{iso, millis, now, text},
};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
pub(super) struct Live {
    nodes: HashMap<String, Value>,
    events: HashMap<String, VecDeque<Value>>,
    sequence: u64,
    pub state: Value,
}

impl Live {
    fn apply(&mut self, cfg: &Config, node: &str) -> bool {
        let last = self.nodes.get(node);
        let mut incoming = read(&cfg.dir, node).ok();
        if let (Some(new), Some(old)) = (&incoming, last)
            && new["epoch"] == old["epoch"]
            && new["sequence"].as_u64() < old["sequence"].as_u64()
        {
            incoming = None
        }
        let current = incoming.as_ref().is_some_and(fresh);
        let Some(mut value) = incoming.or_else(|| last.cloned()) else {
            return false;
        };
        if let Some(old) = last {
            if old["epoch"] == value["epoch"]
                && old["sequence"] == value["sequence"]
                && current == (old["host"]["status"] != "unavailable")
            {
                return false;
            }
            if value["host"]["sources"]["terminals"] != true {
                for k in ["contexts", "sessions", "aliases"] {
                    value[k] = old[k].clone()
                }
            }
        }
        let t = now();
        let events = self.events.entry(node.to_owned()).or_default();
        if let Some(rows) = value["events"].as_array_mut() {
            for mut event in rows.drain(..) {
                if !millis(&event["time"]).is_some_and(|at| (-60000..=180000).contains(&(t - at))) {
                    continue;
                }
                if let Some(n) = events.iter().position(|e| e["id"] == event["id"]) {
                    if events[n]["time"] == event["time"] && events[n]["status"] == event["status"]
                    {
                        continue;
                    }
                    events.remove(n);
                }
                self.sequence += 1;
                event["sequence"] = self.sequence.into();
                events.push_back(event);
                if events.len() > 2000 {
                    events.pop_front();
                }
            }
        }
        if !current || value["host"]["sources"]["terminals"] != true {
            for s in value["sessions"].as_array_mut().into_iter().flatten() {
                s["status"] = "stale".into()
            }
        }
        if !current {
            value["host"]["status"] = "unavailable".into();
            value["host"]["staleSince"] = value["host"]["sampledAt"].clone();
        }
        let continuous = current
            && last.is_some_and(|old| {
                old["epoch"] == value["epoch"]
                    && old["host"]["status"] != "unavailable"
                    && old["sequence"].as_u64().map(|n| n + 1) == value["sequence"].as_u64()
            });
        if !continuous {
            value["host"]["gap"] = true.into()
        }
        self.nodes.insert(node.into(), value);
        true
    }

    /// The block of this computer's own collector for the moment `at`. A paired computer cannot send one.
    fn platform(&self, cfg: &Config, at: i64) -> Option<Value> {
        let mut block = self.nodes.get(cfg.nodes.last()?)?.get("platform")?.clone();
        // The computer of our CI is there without agents and without metrics too. Then nobody knows its load.
        let ci = block["ci"]["computer"].clone();
        if let Some(rows) = block["computers"].as_array_mut()
            && ci.is_string()
            && !cfg.nodes.iter().any(|n| ci == n.as_str())
            && !rows.iter().any(|c| c["id"] == ci)
        {
            rows.push(json!({"id":ci,"sampledAt":null,"cpu":null,"memory":null}))
        }
        aged(&mut block, at);
        for c in block["computers"].as_array_mut().into_iter().flatten() {
            let id = text(&c["id"]).to_owned();
            c["label"] = cfg.labels[&id].as_str().unwrap_or(&id).into()
        }
        for e in block["events"].as_array_mut().into_iter().flatten() {
            let branch = e.as_object_mut().and_then(|e| e.remove("branch"));
            e["session"] = branch.and_then(|b| self.worker(text(&b))).into()
        }
        Some(block)
    }

    /// The one connected worker on this branch. Two of them, or a shared branch, belong to nobody.
    fn worker(&self, branch: &str) -> Option<String> {
        if matches!(branch, "" | "main" | "master") {
            return None;
        }
        let mut found = self
            .nodes
            .values()
            .flat_map(|v| v["sessions"].as_array().into_iter().flatten())
            .filter(|s| s["role"] == "worker" && s["status"] == "connected")
            // A computer that sends no branches has the branch as the folder name of the worker.
            .filter(|s| s.get("branch").unwrap_or(&s["name"]) == branch);
        let id = text(&found.next()?["id"]).to_owned();
        found.next().is_none().then_some(id)
    }

    /// The state as it is right now. Without this a page that opens late would take an old sample for a young one.
    /// It leaves the kept state alone, because `sync` finds by that one what the open pages still have to get.
    pub fn current(&self) -> Value {
        let mut state = self.state.clone();
        if let Some(block) = state.get_mut("platform") {
            let at = now();
            aged(block, at);
            state["sampledAt"] = json!(iso(at))
        }
        state
    }

    pub fn sync(&mut self, cfg: &Config, can_show: bool) -> bool {
        let mut changed = self.state["canShow"] != can_show;
        let t = now();
        for node in &cfg.nodes {
            changed |= self.apply(cfg, node);
            if let Some(events) = self.events.get_mut(node) {
                let before = events.len();
                events.retain(|e| millis(&e["time"]).is_some_and(|at| t - at <= 180000));
                changed |= before != events.len()
            }
        }
        // A sample can get too old while nothing new arrives. The files above can be younger than `t`.
        let at = now();
        let platform = self.platform(cfg, at);
        changed |= platform.as_ref() != self.state.get("platform");
        if !changed {
            return false;
        }
        let mut hosts = vec![];
        let mut aliases = json!({});
        let mut sessions = vec![];
        let mut contexts = vec![];
        let mut gap = false;
        for node in &cfg.nodes {
            let mut host = json!({"id":node,"status":"unavailable","gap":true,"coverage":"No host-local snapshot received"});
            if let Some(value) = self.nodes.get(node) {
                host = value["host"].clone();
                for mut s in value["sessions"].as_array().into_iter().flatten().cloned() {
                    if let Some(obj) = s.as_object_mut() {
                        obj.remove("icon");
                        obj.remove("branch");
                    }
                    sessions.push(s);
                }
                contexts.extend(value["contexts"].as_array().into_iter().flatten());
                for (k, v) in value["aliases"].as_object().into_iter().flatten() {
                    aliases[k] = v.clone()
                }
            }
            host["label"] = cfg.labels[node].as_str().unwrap_or(node).into();
            host["role"] = if Some(node) == cfg.nodes.last() {
                "viewer"
            } else {
                "sender"
            }
            .into();
            gap |= host["gap"] == true;
            hosts.push(host);
        }
        let events: Vec<_> = cfg
            .nodes
            .iter()
            .filter_map(|n| self.events.get(n))
            .flatten()
            .collect();
        self.state = json!({"hosts":hosts,"contexts":contexts,"sessions":sessions,"events":events,"aliases":aliases,
            "gap":gap,"sequence":self.sequence,"canShow":can_show,"sampledAt":iso(at)});
        if let Some(block) = platform {
            self.state["platform"] = block
        }
        true
    }
    pub fn icon(&self, id: &str) -> Option<(&str, &str)> {
        let node = id.split_once(':')?.0;
        let row = self.nodes.get(node)?["sessions"]
            .as_array()?
            .iter()
            .find(|r| text(&r["id"]) == id)?;
        Some((row["icon"].as_str()?, row["iconRevision"].as_str()?))
    }
}
