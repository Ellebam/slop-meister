use slop_core::Command;
const FLAGS: &[(&str, usize)] = &[
    ("repo", 1),
    ("plot", 1),
    ("workspace", 1),
    ("issue-id", 1),
    ("kickoff", 1),
    ("tool", 1),
    ("session", 1),
    ("evidence", 1),
    ("pid", 1),
    ("reason", 1),
    ("host", 1),
];
pub const COMMANDS: &[Command] = &[
    Command {
        path: &["claims", "inspect"],
        flags: FLAGS,
    },
    Command {
        path: &["claims", "backlog"],
        flags: FLAGS,
    },
    Command {
        path: &["claims", "reconcile"],
        flags: FLAGS,
    },
    Command {
        path: &["claims", "close"],
        flags: FLAGS,
    },
    Command {
        path: &["claims", "release"],
        flags: FLAGS,
    },
];
pub(crate) mod github;
use clap::ArgMatches;
use github::{CLAIM, Repo, labels};
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state};
use slop_spine::ship::git;
use std::path::{Path, PathBuf};

pub(crate) const ALREADY_CLAIMED: &str = "issue already claimed by another workspace";

pub struct Claim {
    repo: Repo,
    id: u64,
    _guard: Lock,
}

pub fn number(input: &str) -> Result<u64, String> {
    if input.starts_with('0') || !input.bytes().all(|c| c.is_ascii_digit()) {
        return Err("issue identifier must be a positive integer".into());
    }
    input.parse().map_err(|_| "invalid issue number".into())
}

fn config(ws: &Path) -> Result<PathBuf, String> {
    let dir =
        PathBuf::from(git(ws, &["rev-parse", "--absolute-git-dir"])?).join("slopmeister-config");
    if dir
        .canonicalize()
        .map_err(|_| "missing launch configuration")?
        != dir
    {
        return Err("unsafe issue state".into());
    }
    Ok(dir)
}

impl Claim {
    pub fn begin(root: &Path, ws: &Path, id: u64) -> Result<Self, String> {
        let repo = Repo::open(root)?;
        let guard = repo.lock(id)?;
        let records = repo.records()?;
        let mut own = false;
        for r in records.iter().filter(|r| r["issue"] == id) {
            if r["workspace"] != json!(ws) || own {
                return Err(ALREADY_CLAIMED.into());
            }
            own = r["phase"] == "claimed" || r["claim_attempted"] == true;
        }
        let item = repo.issue(id)?;
        if item["state"] != "open" {
            return Err("issue closed".into());
        }
        if !own && labels(&item)?.contains(&CLAIM) {
            return Err(ALREADY_CLAIMED.into());
        }
        Ok(Self {
            repo,
            id,
            _guard: guard,
        })
    }
    pub fn pending(&self, ws: &Path, plot: &str, kickoff: &Path) -> Result<(), String> {
        let dir = config(ws)?;
        let path = dir.join("issue.json");
        let mut previous = Value::Null;
        if path.try_exists().map_err(|e| e.to_string())? {
            previous = state::load(&path).map_err(|_| "unreadable previous claim")?;
            if previous["issue"] != self.id
                || previous["repository"] != self.repo.name
                || previous["workspace"] != json!(ws)
                || !matches!(previous["phase"].as_str(), Some("pending" | "claimed"))
            {
                return Err("workspace already assigned".into());
            }
        }
        // The installed checkout is a symlink. Keep the kickoff file itself subject to verification.
        let kickoff = kickoff
            .parent()
            .ok_or("missing kickoff directory")?
            .canonicalize()
            .map_err(|_| "missing kickoff directory")?
            .join(kickoff.file_name().ok_or("missing kickoff")?);
        if kickoff.is_symlink() {
            return Err("unsafe kickoff".into());
        }
        let text = std::fs::read_to_string(&kickoff).map_err(|_| "missing kickoff")?;
        let mut history = previous["previous_deliveries"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if let Some(delivery) = previous.get("delivery") {
            history.push(json!({"delivery":delivery,"kickoff_sha256":previous["kickoff_sha256"]}));
        }
        let home = std::env::var_os("HOME").ok_or("missing home")?;
        let receipt = json!({"version":1,"repository":self.repo.name,"issue":self.id,"workspace":ws,"plot":plot,"tasks":"github",
            "slopmeister":Path::new(&home).join(".slopmeister/checkout"),"kickoff":kickoff,
            "kickoff_sha256":crate::workspace::hash(text.trim_end_matches('\n').as_bytes()),"previous_deliveries":history,
            "phase":if previous["phase"]=="claimed"{"claimed"}else{"pending"}});
        state::save(&path, &receipt).map_err(|_| "cannot save issue receipt".into())
    }
    pub fn confirm(&self, ws: &Path, proof: &Value) -> Result<(), String> {
        let path = config(ws)?.join("issue.json");
        let mut r: Value = state::load(&path).map_err(|_| "invalid issue receipt")?;
        if r["issue"] != self.id
            || r["workspace"] != json!(ws)
            || r["repository"] != self.repo.name
            || !matches!(r["phase"].as_str(), Some("pending" | "claimed"))
        {
            return Err("foreign issue receipt".into());
        }
        r["delivery"] = proof.clone();
        if let Some(fields) = r["delivery"].as_object_mut() {
            fields.remove("orca_session");
        }
        crate::clients::verify(&r)?;
        state::save(&path, &r).map_err(|_| "cannot bind delivery")?;
        let issue = self.repo.issue(self.id)?;
        if issue["state"] != "open" {
            return Err("issue closed".into());
        }
        if labels(&issue)?.contains(&CLAIM) {
            if r["phase"] != "claimed" && r["claim_attempted"] != true {
                return Err("claim belongs to another worker".into());
            }
        } else {
            if !self
                .repo
                .pages("labels")?
                .iter()
                .any(|l| l["name"] == CLAIM)
            {
                self.repo.call(
                    "POST",
                    "labels",
                    &[
                        "name=agent:claimed",
                        "color=1d76db",
                        "description=A delivered agent worker owns this issue",
                    ],
                )?;
            }
            r["claim_attempted"] = true.into();
            state::save(&path, &r).map_err(|_| "cannot save claim attempt")?;
            self.repo.call(
                "POST",
                &format!("issues/{}/labels", self.id),
                &["labels[]=agent:claimed"],
            )?;
            if !labels(&self.repo.issue(self.id)?)?.contains(&CLAIM) {
                return Err("worker delivered, claim unconfirmed".into());
            }
        }
        r["phase"] = "claimed".into();
        state::save(&path, &r).map_err(|_| "cannot save confirmed claim".into())
    }
}

pub(crate) fn run(action: &str, m: &ArgMatches) -> Result<Value, String> {
    let mut fields = std::collections::BTreeMap::new();
    for &(key, _) in FLAGS {
        if let Some(v) = m.get_one::<String>(key) {
            fields.insert(key.to_owned(), v.clone());
        }
    }
    if let Some(host) = fields.remove("host") {
        return crate::remote::request(
            &host,
            slop_core::api::envelope::Operation::Claims,
            json!({"host":host,"action":action,"fields":fields}),
            !matches!(action, "backlog" | "inspect"),
        );
    }
    execute(action, &fields)
}

pub(crate) fn execute(
    action: &str,
    fields: &std::collections::BTreeMap<String, String>,
) -> Result<Value, String> {
    if !COMMANDS.iter().any(|c| c.path[1] == action)
        || fields.iter().any(|(k, v)| {
            k == "host"
                || !FLAGS.iter().any(|f| f.0 == k)
                || v.is_empty()
                || v.chars().any(char::is_control)
        })
    {
        return Err("unsupported claim operation or argument".into());
    }
    let arg = |k: &str| fields.get(k).map(String::as_str);
    if action == "backlog" {
        return Repo::open(Path::new(arg("repo").unwrap_or(".")))?
            .backlog(arg("plot").ok_or("missing planet")?);
    }
    let ws = Path::new(arg("workspace").ok_or("missing workspace")?)
        .canonicalize()
        .map_err(|_| "invalid workspace")?;
    lifecycle(
        action,
        &ws,
        arg("plot"),
        arg("issue-id").map(number).transpose()?,
        arg("reason"),
        None,
    )
}

fn recover_pending_delivery(ws: &Path, saved: &Value, r: &mut Value) -> Result<(), String> {
    let handle = std::env::var("ORCA_TERMINAL_HANDLE").map_err(
        |_| "unverified occupant: no calling terminal, run this in the worker's own terminal",
    )?;
    let worker =
        crate::workspace::calling(ws, &handle).map_err(|e| format!("unverified occupant: {e}"))?;
    let identity = crate::meter::identity::Identity::read(ws)
        .map_err(|e| format!("unverified occupant: {e}"))?;
    if identity.tool != "agy" || saved["tool"] != "agy" {
        return Err("unverified occupant: not an agy session".into());
    }
    let kickoff = Path::new(
        r["kickoff"]
            .as_str()
            .ok_or("unverified occupant: missing kickoff")?,
    );
    let evidence = kickoff
        .parent()
        .ok_or("unverified occupant: missing kickoff")?
        .join(format!("{}.{}.jsonl", identity.task, identity.tool));
    let mut candidate = r.clone();
    candidate["delivery"] = json!({
        "tool": identity.tool,
        "session": identity.session_id,
        "evidence": evidence,
        "pid": worker["pid"],
        "pid_start": worker["signature"],
    });
    crate::clients::verify(&candidate)?;
    r["delivery"] = candidate["delivery"].take();
    Ok(())
}

pub(crate) fn lifecycle(
    action: &str,
    ws: &Path,
    plot: Option<&str>,
    expected: Option<u64>,
    reason: Option<&str>,
    stop: Option<&dyn Fn() -> Result<(), String>>,
) -> Result<Value, String> {
    let repo = Repo::open(ws)?;
    let dir = config(ws)?;
    let path = dir.join("issue.json");
    let prior: Value = state::load(&path).map_err(|_| "missing claim receipt")?;
    let id = prior["issue"].as_u64().ok_or("invalid issue identifier")?;
    let guard = repo.lock(id)?;
    let mut r: Value = state::load(&path).map_err(|_| "claim changed")?;
    let saved: Value =
        state::load(&dir.join("state.json")).map_err(|_| "invalid workspace state")?;
    if prior != r
        || r["version"] != 1
        || r["tasks"] != "github"
        || r["repository"] != repo.name
        || r["workspace"] != json!(ws)
        || r["plot"] != saved["plot"]
        || saved["worktree"] != r["workspace"]
        || saved["commit"] != "allow"
        || crate::workspace::plot_shipping(&saved) != "allow"
        || saved["ship_target"]["remote"] != repo.remote
        || plot.is_some_and(|p| r["plot"] != p)
        || expected.is_some_and(|n| n != id)
    {
        return Err("inconsistent issue association".into());
    }
    // Abandon runs under the launcher's existing roster lock.
    let _owner = if action == "inspect" || stop.is_some() {
        None
    } else {
        Some(crate::node::guard(
            saved["plot"].as_str().ok_or("missing planet")?,
            saved["manager_run"].as_str(),
        )?)
    };
    let issue = repo.issue(id)?;
    let processes = crate::workspace::occupants(ws)?;
    if action == "inspect" {
        return Ok(json!({"receipt":r,"issue":issue,"processes":processes,"evidence":path}));
    }
    if repo
        .records()?
        .iter()
        .any(|v| v["issue"] == id && v["workspace"] != r["workspace"])
    {
        return Err("another preserved owner".into());
    }
    if !matches!(
        r["phase"].as_str(),
        Some("pending" | "claimed" | "closing" | "abandoning")
    ) {
        return Err("inactive claim".into());
    }
    if action == "close"
        && r["phase"] == "pending"
        && r["delivery"].is_null()
        && !processes.is_empty()
    {
        recover_pending_delivery(ws, &saved, &mut r)?;
    }
    if processes
        .iter()
        .any(|p| p["pid"] != r["delivery"]["pid"] || p["signature"] != r["delivery"]["pid_start"])
    {
        return Err(if r["delivery"].is_null() {
            "unverified occupant: missing delivery"
        } else {
            "unverified occupant: occupant mismatch"
        }
        .into());
    }
    if action == "reconcile" {
        if processes.is_empty() {
            return Err("no live worker to reconcile".into());
        }
        Claim {
            repo,
            id,
            _guard: guard,
        }
        .confirm(ws, &r["delivery"])?;
        return Ok(json!({"issue":id,"phase":"claimed"}));
    }
    let claimed = labels(&issue)?.contains(&CLAIM);
    if r["phase"] == "pending"
        && claimed
        && (issue["state"] == "open" || r["claim_attempted"] != true)
    {
        return Err("claim label ownership unconfirmed".into());
    }
    if action == "close" {
        if !r["delivery"].is_null() {
            crate::clients::verify(&r)?;
        }
        if issue["state"] == "open" {
            if r["delivery"].is_null() {
                return Err("missing delivery".into());
            }
            let reason = match reason.unwrap_or("completed") {
                "completed" => "state_reason=completed",
                "not-planned" => "state_reason=not_planned",
                _ => return Err("invalid close reason".into()),
            };
            r["phase"] = "closing".into();
            state::save(&path, &r).map_err(|_| "cannot persist close attempt")?;
            repo.call("PATCH", &format!("issues/{id}"), &["state=closed", reason])?;
            if repo.issue(id)?["state"] != "closed" {
                return Err("issue close unconfirmed".into());
            }
        }
        r["phase"] = "closed".into();
    } else if action == "release" && issue["state"] == "open" {
        if let Some(stop) = stop {
            stop()?;
        } else if !processes.is_empty() {
            return Err("release requires a stopped worker".into());
        }
        r["phase"] = "abandoning".into();
        state::save(&path, &r).map_err(|_| "cannot persist release attempt")?;
        r["phase"] = "released".into();
    } else {
        return Err("release requires an open issue and stopped worker".into());
    }
    if claimed {
        repo.call(
            "DELETE",
            &format!("issues/{id}/labels/agent%3Aclaimed"),
            &[],
        )?;
        if labels(&repo.issue(id)?)?.contains(&CLAIM) {
            return Err("claim release unconfirmed".into());
        }
    }
    state::save(&path, &r).map_err(|_| "cannot save issue result")?;
    Ok(json!({"issue":id,"phase":r["phase"]}))
}

#[cfg(test)]
mod tests;
