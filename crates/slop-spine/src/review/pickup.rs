use super::{History, Result, Session, Verdict, cap, history, next_round, now, read};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const LIFETIME: i64 = 24 * 60 * 60;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Pickup {
    pub(super) number: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) heads: Vec<String>,
    task: String,
    run: String,
    environment: String,
    pub(super) mode: String,
    pub(super) round: u32,
    pub(super) at: i64,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    pub(super) subject: String,
    #[serde(default)]
    pub(super) target: String,
}

// The launcher records a role in state.json and the actual Orca Run in the task inbox.
fn board_run(s: &Session) -> Result<String> {
    let checked = |run: &str| {
        if run.strip_prefix("run_").is_some_and(|id| {
            (6..=40).contains(&id.len()) && slop_core::api::hex::is_lower_hex(id, id.len())
        }) {
            Ok(run.to_owned())
        } else {
            Err("invalid worker Run, check the task inbox".into())
        }
    };
    if s.launch.run.starts_with("run_") {
        return checked(&s.launch.run);
    }
    if s.launch.run != "worker" {
        return Err("not a worker session".into());
    }
    let dir = match std::env::var_os("PLOT_SESSION_STATE_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?)
            .join(".slopmeister/checkout/tmp/plot-session"),
    };
    let file = dir.join(format!("{}.run", s.launch.task));
    let run = read(&file, true).map_err(|_| "missing or unsafe task inbox")?;
    checked(run.trim_end())
}

pub(super) fn fresh(at: i64, current: i64) -> bool {
    at > 0 && (0..LIFETIME).contains(&current.saturating_sub(at))
}

// A verified operator commit may already have replaced the frozen base.
fn subject(s: &Session, mode: &str) -> Result<String> {
    super::subject(s, if mode == "plan" { "plan" } else { "end" })
}

pub(super) fn target(
    s: &Session,
    h: &History,
    old: &Verdict,
    round: u32,
    archived: bool,
) -> Result<Pickup> {
    let mode = &old.mode;
    let role = super::role(s, mode)?;
    if old.owner != s.binding()
        || (super::pinned(s, mode)? != old.tool && !(mode == "end" && old.tool == "agy"))
    {
        return Err("foreign review".into());
    }
    let run = board_run(s)?;
    let subject = subject(s, mode)?;
    if mode == "end" {
        let support = super::matching(s, h, "diff", &subject, super::pinned(s, "diff")?)
            .map_err(|_| "review the current diff first")?;
        if !support.passed() {
            return Err("resolve the failed support review first".into());
        }
    }
    let head = if mode == "end" {
        s.git(&["rev-parse", "HEAD"])?
    } else {
        String::new()
    };
    let count = h
        .rounds
        .get(&super::key(s, mode, &old.tool))
        .map_or(0, Vec::len)
        + usize::from(!archived);
    let target = super::digest(
        json!([
            old.owner,
            run,
            mode,
            role,
            old.tool,
            old.subject,
            old.at,
            subject,
            head,
            round,
            count
        ])
        .to_string(),
    );
    Ok(Pickup {
        number: 0,
        heads: Vec::new(),
        task: s.launch.task.clone(),
        run,
        environment: s.launch.environment.clone(),
        mode: mode.clone(),
        owner: old.owner.clone(),
        subject,
        target,
        round,
        at: now(),
    })
}

pub(super) fn authorized(s: &Session, h: &History, k: &str, round: u32) -> Result<bool> {
    let old = h
        .rounds
        .get(k)
        .and_then(|v| v.last())
        .ok_or("missing previous review")?;
    let mut expected = target(s, h, old, round, true)?;
    Ok(h.exceptions.values().any(|e| {
        expected.at = e.at;
        expected.number = e.number;
        *e == expected && fresh(e.at, now())
    }))
}

fn question(grant: &Pickup, role: &str) -> Value {
    if !grant.heads.is_empty() {
        return json!({
            "title":"Waive the remaining test guide objection?",
            "context":format!("Review diff as support for {}. Only the guide procedure is disputed. No permission to push or merge. Commits {}. Subject {}. Request {}", grant.task,grant.heads.join(", "),grant.subject,grant.target),
            "options":["Waive this diff review","Keep delivery blocked"]
        });
    }
    let mode = &grant.mode;
    json!({
        "title":format!("Approve {mode} round {}?",grant.round),
        "context":format!("Review {mode} as {role} for {}. Subject {}. Request {}", grant.task,grant.subject,grant.target),
        "options":["One more review round","Abandon this attempt and restart the task"]
    })
}

fn direction(s: &Session, neon: bool) -> String {
    if neon {
        format!(" --direction {}-to-agy", s.settings.roles["worker"].tool)
    } else {
        String::new()
    }
}

pub(super) fn status(s: &Session, h: &History, mode: &str, k: &str) -> Result<Value> {
    let role = super::role(s, mode)?;
    let active = h.active.get(k);
    let prior = active.or_else(|| h.rounds.get(k)?.last());
    let limit = cap(s, mode);
    let round = match active {
        Some(old) => next_round(s, h, old)?,
        None => h.next.get(k).copied().unwrap_or(1),
    };
    let grant = match active {
        Some(old) if round > limit => Some(target(s, h, old, round, false)?),
        _ => None,
    };
    let subject = match &grant {
        Some(pickup) => pickup.subject.clone(),
        None => subject(s, mode)?,
    };
    let tool = if k == super::NEON {
        "agy"
    } else {
        super::pinned(s, mode)?
    };
    let role = if k == super::NEON { "agy" } else { role };
    let direction = direction(s, k == super::NEON);
    let current = super::matching(s, h, mode, &subject, tool).is_ok_and(Verdict::passed);
    let guide = if mode == "diff" {
        " --guide <guide>"
    } else {
        ""
    };
    let mut result = json!({"mode":mode,"role":role,"subject":subject,"current":current,
        "previous":prior,"cap":limit,"next_round":round,"next":format!("slop review run --mode {mode}{direction} --prompt-file <file>{guide}")});
    if active.is_some() {
        result["next"] = format!("slop review replace --mode {mode}{direction}").into();
        if let Some(grant) = grant {
            result["manager"] = match super::manager::challenge(s, &grant)? {
                Some((route, line)) => {
                    json!({"route":route,"reply":line,"next":format!("slop review replace --mode {mode}{direction} --manager-answer <chat-id>")})
                }
                None => json!(
                    "No saved manager. If the board is unavailable stop before asking for a round."
                ),
            };
            result["question"] = question(&grant, role);
            if mode == "diff"
                && let Ok(waiver) = super::waiver::target(s, h)
            {
                result["waiver"] = question(&waiver, role);
            }
            result["next"] = format!("slop --json review replace --mode {mode}{direction} --status | jq -e '.result.question' | slop board post --run {}", grant.run).into();
            result["pickup"] = format!(
                "slop board pickup --once --run {} --board <board> --number <number>",
                grant.run
            )
            .into();
        }
        if current {
            result["next"] = "Use the current review. No replacement needed.".into();
        }
    } else if round > limit && !authorized(s, h, k, round)? {
        result["next"] =
            "Approval expired or target changed. Restore the approved subject or restart the task."
                .into();
    }
    Ok(result)
}

// Hold the session lock from the board read through the consuming request and receipt write.
pub struct PendingPickup {
    session: Session,
    pickup: Pickup,
    used: bool,
    neon: bool,
}

impl PendingPickup {
    pub fn prepare(
        q: &Value,
        run: &str,
        environment: &str,
    ) -> std::result::Result<Self, &'static str> {
        let session = Session::open(Path::new(".")).map_err(|_| "session busy or unsafe")?;
        let s = &session;
        if board_run(s).as_deref() != Ok(run) || s.launch.environment != environment {
            return Err("foreign board owner");
        }
        let h = history(s).map_err(|_| "invalid review history")?;
        let wrong = "review target differs, check slop review replace --mode <mode> --status. Use slop board withdraw --run <run> --board <board> --number <number> for stale requests before take or after expiry";
        let mode = q["context"]
            .as_str()
            .and_then(|v| v.strip_prefix("Review "))
            .and_then(|v| v.split_once(' '))
            .ok_or(wrong)?
            .0;
        let role = super::role(s, mode).map_err(|_| wrong)?;
        let neon = mode == "end"
            && q["context"]
                .as_str()
                .is_some_and(|v| v.starts_with("Review end as agy for "))
            && super::pinned(s, mode).map_err(|_| wrong)? != "agy";
        let role = if neon { "agy" } else { role };
        let number = q["number"].as_u64().ok_or(wrong)?;
        let used = h.exceptions.get(&number.to_string());
        let waiver = q["answer"]["option"] == "Waive this diff review";
        // After replace, a lost ack can only confirm the exact receipt already spent.
        let pickup = if let Some(spent) = used {
            let saved: Pickup = s
                .load(&format!("pickup-{number}.json"))
                .map_err(|_| wrong)?;
            if saved.owner != s.binding()
                || saved.run != run
                || saved.mode != mode
                || saved.number != number
                || q["answer"]["taken_at"] != saved.at
                || spent != &saved
            {
                return Err("board answer already used");
            }
            saved
        } else {
            let tool = if neon {
                "agy"
            } else {
                super::pinned(s, mode).map_err(|_| wrong)?
            };
            let old = h
                .active
                .get(&super::key(s, mode, tool))
                .filter(|v| v.mode == mode)
                .ok_or(wrong)?;
            let round = next_round(s, &h, old).map_err(|_| wrong)?;
            if round <= cap(s, mode) {
                return Err("no capped review");
            }
            let mut pickup = if waiver {
                super::waiver::target(s, &h)
            } else {
                target(s, &h, old, round, false)
            }
            .map_err(|_| wrong)?;
            pickup.number = number;
            pickup.at = old.at;
            pickup
        };
        if waiver != !pickup.heads.is_empty() {
            return Err(wrong);
        }
        let expected = question(&pickup, role);
        if ["title", "context", "options"]
            .iter()
            .any(|&k| q[k] != expected[k])
            || ["actions", "table", "input", "images", "approve_all"]
                .iter()
                .any(|&k| q.get(k).is_some())
            || q.get("recommendation").is_some_and(|v| v != "")
        {
            return Err(wrong);
        }
        Ok(Self {
            session,
            pickup,
            used: used.is_some(),
            neon,
        })
    }

    pub fn save(mut self, at: i64) -> std::result::Result<String, &'static str> {
        let disk =
            "cannot save review receipt, check disk space and ownership then retry the same pickup";
        if at < self.pickup.at || !fresh(at, now()) {
            return Err("expired board answer, request a new answer");
        }
        self.pickup.at = at;
        let name = format!("pickup-{}.json", self.pickup.number);
        let s = &self.session;
        if s.dir.join(&name).try_exists().map_err(|_| disk)? {
            if s.load::<Pickup>(&name).map_err(|_| disk)? != self.pickup {
                return Err("different pickup already recorded");
            }
        } else {
            s.save(&name, &self.pickup).map_err(|_| disk)?;
        }
        let number = self.pickup.number;
        if !self.pickup.heads.is_empty() && !self.used {
            let mut h = history(s).map_err(|_| disk)?;
            h.exceptions.insert(number.to_string(), self.pickup.clone());
            s.save("reviews.json", &h).map_err(|_| disk)?;
        }
        // State save syncs each file. The renames must also survive before board deletion.
        std::fs::File::open(&s.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| disk)?;
        if !self.pickup.heads.is_empty() {
            return Ok(format!("slop deliver --check --diff-waiver {number}"));
        }
        let direction = direction(s, self.neon);
        if self.used {
            return Ok(format!(
                "Answer already used. Check slop review replace --mode {}{direction} --status",
                self.pickup.mode
            ));
        }
        Ok(format!(
            "slop review replace --mode {}{direction} --board-answer {}",
            self.pickup.mode, self.pickup.number
        ))
    }
}

pub(super) fn consume(
    s: &Session,
    h: &mut History,
    old: &Verdict,
    next: u32,
    number: Option<&str>,
) -> Result<()> {
    let number = number
        .and_then(|n| n.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .ok_or("round limit reached, need a positive --board-answer")?;
    let pickup: Pickup = s.load(&format!("pickup-{number}.json"))?;
    if pickup.mode != old.mode {
        return Err("foreign board pickup for another mode".into());
    }
    let mut expected = target(s, h, old, next, false)?;
    expected.number = number;
    expected.at = pickup.at;
    if pickup != expected || pickup.at < old.at || !fresh(pickup.at, now()) {
        return Err("foreign board pickup or wrong round or expired answer".into());
    }
    h.exceptions.insert(number.to_string(), pickup);
    Ok(())
}

#[test]
fn pickup_expires_after_one_day() {
    assert!(fresh(1, LIFETIME));
    assert!(!fresh(1, LIFETIME + 1));
    assert!(!fresh(2, 1));
}
