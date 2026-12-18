use super::{History, Result, Session, Verdict, cap, history, next_round, now, read};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const LIFETIME: i64 = 24 * 60 * 60;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pickup {
    number: u64,
    task: String,
    run: String,
    environment: String,
    pub(super) mode: String,
    pub(super) round: u32,
    at: i64,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    subject: String,
}

// The launcher records a role in state.json and the actual Orca Run in the task inbox.
pub(super) fn board_run(s: &Session) -> Result<String> {
    if s.launch.run.starts_with("run_") {
        return Ok(s.launch.run.clone());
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
    Ok(run.trim_end().into())
}

pub(super) fn fresh(at: i64, current: i64) -> bool {
    at > 0 && (0..LIFETIME).contains(&current.saturating_sub(at))
}

impl Pickup {
    pub(super) fn new(s: &Session, number: u64, run: &str, old: &Verdict, round: u32) -> Self {
        Self {
            number,
            task: s.launch.task.clone(),
            run: run.into(),
            environment: s.launch.environment.clone(),
            mode: old.mode.clone(),
            owner: old.owner.clone(),
            subject: old.subject.clone(),
            round,
            at: now(),
        }
    }

    pub(super) fn belongs_to(&self, s: &Session) -> bool {
        self.owner == s.binding()
            && self.task == s.launch.task
            && self.environment == s.launch.environment
            && board_run(s).is_ok_and(|run| run == self.run)
    }
}

// Hold the session lock from the board read through the consuming request and receipt write.
pub struct PendingPickup {
    session: Session,
    pickup: Pickup,
}

impl PendingPickup {
    pub fn prepare(
        number: u64,
        run: &str,
        environment: &str,
    ) -> std::result::Result<Self, &'static str> {
        let session = Session::open(Path::new(".")).map_err(|_| "session busy or unsafe")?;
        let s = &session;
        if board_run(s).as_deref() != Ok(run) || s.launch.environment != environment {
            return Err("foreign board owner");
        }
        let h = history(s).map_err(|_| "invalid review history")?;
        if h.exceptions.contains_key(&number.to_string())
            || !s
                .dir
                .join(format!("pickup-{number}.json"))
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err("board answer already recorded");
        }
        // For pickup, compare every code review against the frozen candidate
        // even after the operator has committed and verified its tree.
        let current =
            |v: &Verdict| super::subject(s, if v.mode == "plan" { "plan" } else { "end" });
        let mut target = None;
        for old in h.active.values() {
            if old.round < cap(s, &old.mode) || old.owner != s.binding() {
                continue;
            }
            // A CI fix needs its support approval before its end review can run.
            if old.mode == "end"
                && h.active.values().any(|v| {
                    v.mode == "diff" && (v.code != 0 || current(v).as_ref() != Ok(&v.subject))
                })
            {
                continue;
            }
            // Delivery keeps earlier passing verdicts active while a later review runs.
            let earlier = h.active.values().any(|other| {
                matches!(
                    (old.mode.as_str(), other.mode.as_str()),
                    ("plan", "diff" | "security" | "end")
                        | ("diff", "security" | "end")
                        | ("security", "end")
                )
            });
            if earlier
                && old.code == 0
                && current(old).map_err(|_| "cannot verify earlier review")? == old.subject
            {
                continue;
            }
            let round = next_round(s, &h, old).map_err(|_| "invalid round")?;
            if round > cap(s, &old.mode) && target.replace((old, round)).is_some() {
                return Err("ambiguous extra review round");
            }
        }
        let (old, round) = target.ok_or("no capped review")?;
        let pickup = Pickup::new(s, number, run, old, round);
        Ok(Self { session, pickup })
    }

    pub fn save(self) -> Result<()> {
        self.session
            .save(&format!("pickup-{}.json", self.pickup.number), &self.pickup)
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
    if pickup.number != number
        || !pickup.belongs_to(s)
        || pickup.mode != old.mode
        || pickup.subject != old.subject
        || pickup.round != next
        || pickup.at < old.at
        || !fresh(pickup.at, now())
    {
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
