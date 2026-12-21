use super::{
    MINUTE, ORPHAN,
    ci::{Action as CiAction, Provider, Run as CiRun, RunState, Target as CiTarget},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
const STALL: u64 = 15 * MINUTE;
const COMMAND_LIMIT: u64 = 20 * MINUTE;
// A build watch uses about 150 ms of CPU in 20 minutes, an idle dev server about 20 ms.
const CPU_STEP: u64 = 50;
// After the turn ended a small background server must not hide a stopped worker.
const CPU_STEP_ENDED: u64 = 1000;
const CI_STALL: u64 = 10 * MINUTE;
const IDLE: u64 = 20 * MINUTE;
const DAY: u64 = 1440 * MINUTE;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Member {
    pub host: String,
    pub workspace: String,
    pub session: String,
    pub nudged: u64,
    pub since: u64,
}

impl Member {
    pub fn matches(&self, row: &Value) -> bool {
        row["workspace"] == self.workspace
            && row["host"] == self.host
            && row["session"] == self.session
    }
    pub fn item(&self, review: &str) -> Value {
        json!({"workspace":self.workspace,"host":self.host,"orcaSessionId":self.session,"review":review})
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(super) struct CiRunTrack {
    pub cancelled_at: Option<u64>,
    pub restarted_at: Option<u64>,
    pub alerted: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(super) struct CiState {
    pub head: String,
    pub runs: BTreeMap<u64, CiRunTrack>,
}

#[derive(Default)]
pub(super) struct CiDecision {
    pub actions: Vec<CiAction>,
    pub alert: Option<Value>,
    pub alert_runs: Vec<u64>,
    pub clear_due: bool,
    pub fast_tick: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
struct CmdCpu {
    total: u64,
    pids: BTreeMap<u32, u64>,
}

// Existing watchers store 19 fields in declaration order. Keep `stall` at 19 elements for rollback
// compatibility; persist extra watch state as sibling keys on the outer worker row in stalls.json.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Progress {
    latest: u64,
    work: u64,
    response: Option<String>,
    notices: u8,
    last_notice: u64,
    eligible: Option<bool>,
    restart: u64,
    resumed: u64,
    unread: bool,
    quiet: u64,
    pub since: u64,
    removed: Option<String>,
    turn: Option<(String, u64)>,
    offered: Option<(String, u64)>,
    limited: bool,
    uncounted: i64,
    pub board: Option<Value>,
    ci: CiState,
    cmd_pause: u64,
    #[serde(skip)]
    cmd_cpu: Option<CmdCpu>,
}

impl Progress {
    pub fn load_row(row: &Value) -> Result<Self, String> {
        let mut p: Self =
            serde_json::from_value(row["stall"].clone()).map_err(|_| "invalid saved stall")?;
        if let Some(raw) = row.get("cmdCpu")
            && !raw.is_null()
            && let Ok(cpu) = serde_json::from_value::<CmdCpu>(raw.clone())
        {
            p.cmd_cpu = Some(cpu);
        }
        Ok(p)
    }
    pub fn last_wake(&self) -> u64 {
        self.last_notice
    }
    pub fn latest_progress(&self) -> u64 {
        self.latest
    }
    pub fn last_work(&self) -> u64 {
        self.work
    }
    pub fn has_stall_notice(&self) -> bool {
        self.notices > 0
    }
    pub fn has_pending_board(&self) -> bool {
        self.board.as_ref().is_some_and(|b| b["pending"] == true)
    }
    pub fn clear_stall(&mut self, t: u64) {
        if self.has_pending_board() {
            return;
        }
        self.notices = 0;
        self.last_notice = 0;
        self.board = None;
        self.cmd_pause = 0;
        self.cmd_cpu = None;
        self.restart = self.restart.max(t);
        self.resumed = self.resumed.max(t);
        self.quiet = self.quiet.max(t);
    }
    pub fn record(&self, w: &Member) -> Value {
        let mut out = json!({"host":w.host,"workspace":w.workspace,"session":w.session,
            "stall":[self.latest,self.work,self.response,self.notices,self.last_notice,self.eligible,self.restart,self.resumed,self.unread,self.quiet,
            self.since,self.removed,self.turn,self.offered,self.limited,self.uncounted,self.board,self.ci,self.cmd_pause]});
        if let Some(ref cpu) = self.cmd_cpu {
            out["cmdCpu"] = json!(cpu);
        }
        out
    }
    pub fn sent(&mut self, review: &str, t: u64) {
        match review {
            "redispatch" => self.offered = self.turn.clone(),
            "over-limit" => self.limited = true,
            "count-unknown" => self.uncounted = -1,
            "ci-stalled" => {}
            _ => {
                self.notices = if review == "nudge" { 1 } else { 2 };
                self.last_notice = t
            }
        }
    }
    pub fn sent_ci(&mut self, run_ids: &[u64]) {
        for id in run_ids {
            if let Some(track) = self.ci.runs.get_mut(id) {
                track.alerted = true;
            }
        }
    }
    // A proposed write is not durable until its own preflight succeeds.
    pub fn reserve(&mut self, head: &str, action: CiAction, t: u64) -> bool {
        if self.ci.head != head {
            return false;
        }
        let track = self.ci.runs.entry(action.id()).or_default();
        match action {
            CiAction::Cancel(_) if track.cancelled_at.is_none() && track.restarted_at.is_none() => {
                track.cancelled_at = Some(t)
            }
            CiAction::Rerun(_) if track.cancelled_at.is_some() && track.restarted_at.is_none() => {
                track.restarted_at = Some(t)
            }
            _ => return false,
        }
        true
    }

    pub fn clear_unsent(&mut self, head: &str, action: CiAction, t: u64) {
        if self.ci.head != head {
            return;
        }
        let Some(track) = self.ci.runs.get_mut(&action.id()) else {
            return;
        };
        match action {
            CiAction::Cancel(_)
                if track.cancelled_at == Some(t) && track.restarted_at.is_none() =>
            {
                track.cancelled_at = None
            }
            CiAction::Rerun(_) if track.restarted_at == Some(t) => track.restarted_at = None,
            _ => return,
        }
        if *track == CiRunTrack::default() {
            self.ci.runs.remove(&action.id());
        }
    }

    pub fn ci(&mut self, w: &Member, target: &CiTarget, runs: &[CiRun], t: u64) -> CiDecision {
        let mut out = CiDecision::default();
        if self.ci.head != target.head {
            if self.ci.runs.values().any(|r| r.alerted) {
                out.clear_due = true;
            }
            self.ci = CiState {
                head: target.head.clone(),
                runs: BTreeMap::new(),
            };
        }
        let had_alerted = self.ci.runs.values().any(|r| r.alerted);
        let seen: BTreeSet<u64> = runs.iter().map(|r| r.id).collect();
        // A run missing from one page does not prove a previous POST failed.
        self.ci
            .runs
            .retain(|id, track| seen.contains(id) || track.cancelled_at.is_some());

        let mut stalled_now = Vec::new();
        let mut need_alert = false;
        let mut preserve_due = false;
        for run in runs {
            let id = run.id;
            let track = self.ci.runs.get(&id);
            let cancel = track.and_then(|r| r.cancelled_at);
            let restart = track.and_then(|r| r.restarted_at);
            let overdue = |start: u64| t >= start.saturating_add(CI_STALL);
            let reason = match run.state {
                RunState::Unknown | RunState::Cancelling => {
                    preserve_due |= track.is_some_and(|r| r.alerted);
                    if restart.is_some() || cancel.is_none() {
                        continue;
                    }
                    if run.state == RunState::Unknown || !cancel.is_some_and(overdue) {
                        out.fast_tick = true;
                        continue;
                    }
                    "cancel-stalled"
                }
                RunState::ActiveOrOther => {
                    if cancel.is_some_and(|t| !overdue(t)) && restart.is_none() && run.attempt == 1
                    {
                        out.fast_tick = true;
                    } else if cancel.is_none() || run.attempt > 1 {
                        self.ci.runs.remove(&id);
                    } else if let Some(track) = self.ci.runs.get_mut(&id) {
                        track.alerted = false;
                    }
                    continue;
                }
                RunState::Cancelled => {
                    let Some(cancelled) = cancel else { continue };
                    if run.attempt != 1 {
                        continue;
                    }
                    if let Some(sent) = restart {
                        if !overdue(sent) {
                            continue;
                        }
                        "restart-failed"
                    } else if !target.can_restart() {
                        "shipping-denied"
                    } else {
                        out.actions.push(CiAction::Rerun(id));
                        if !overdue(cancelled) {
                            continue;
                        }
                        "restart-pending"
                    }
                }
                RunState::QueuedUnstarted => {
                    if let Some(sent) = restart {
                        if !overdue(sent.max(run.queued_at)) {
                            continue;
                        }
                        "restarted-stalled"
                    } else if let Some(sent) = cancel {
                        if !overdue(sent) {
                            out.fast_tick = true;
                            continue;
                        }
                        "cancel-stalled"
                    } else if !overdue(run.queued_at) {
                        continue;
                    } else if target.provider == Provider::Gitlab {
                        "gitlab"
                    } else if !target.shipping {
                        "shipping-denied"
                    } else if run.attempt == 0 {
                        "unknown-attempt"
                    } else if run.attempt != 1 {
                        "already-restarted"
                    } else {
                        out.actions.push(CiAction::Cancel(id));
                        continue;
                    }
                }
            };
            need_alert |= !self.ci.runs.entry(id).or_default().alerted;
            out.alert_runs.push(id);
            stalled_now.push(json!({"id":id,"url":run.url,"attempt":run.attempt,"reason":reason}));
        }

        if need_alert {
            let mut item = w.item("ci-stalled");
            item["head"] = target.head.clone().into();
            item["branch"] = target.branch.clone().into();
            item["runs"] = Value::Array(stalled_now);
            item["next"] = "Check the run URL, attempt and runner availability. Verify the current head and shipping permission before acting. Do not repeat an uncertain write.".into();
            out.alert = Some(item);
        } else if stalled_now.is_empty() && !preserve_due && had_alerted {
            out.clear_due = true;
            for track in self.ci.runs.values_mut() {
                track.alerted = false;
            }
        }
        out
    }

    pub fn review(&mut self, w: &Member, r: &Value, t: u64) -> Option<Value> {
        if r["activityRead"] != true || r["compactions"] == "incomplete" {
            self.uncounted = self.uncounted.min(0);
            return None;
        }
        let working = r["state"] == "working" && r.get("wait") == Some(&Value::Null);
        let ended =
            r["state"] == "done" && r.get("wait") == Some(&Value::Null) && r["responseAt"].is_u64();
        let count = r["compactions"].as_u64();
        let review = if count.is_none() {
            if !working {
                self.uncounted = self.uncounted.min(0);
                return None;
            }
            if self.uncounted == 0 {
                self.uncounted = t as i64
            }
            if self.uncounted <= 0 || t < self.uncounted as u64 + 6 * MINUTE {
                return None;
            }
            "count-unknown"
        } else {
            self.uncounted = 0;
            if count? < 3 || !(working || ended) {
                return None;
            }
            let turn = r["responseAt"].as_u64().map(|s| (w.session.clone(), s));
            if ended && r["owner"] != "host:local" && self.offered != turn {
                self.turn = turn;
                "redispatch"
            } else if !self.limited {
                "over-limit"
            } else {
                return None;
            }
        };
        let mut item = w.item(review);
        item["owner"] = r["owner"].as_str().unwrap_or("unknown").into();
        Some(item)
    }

    pub fn stall(&mut self, w: &Member, r: &Value, t: u64) -> Option<&'static str> {
        let state = r["state"].as_str()?;
        if r["activityRead"] != true
            || r["compactions"] == "incomplete"
            || state == "unknown"
            || (state != ORPHAN && (r["wait"] == "unknown" || r.get("wait").is_none()))
        {
            self.unread |= self.eligible == Some(true);
            self.eligible = Some(false);
            return None;
        }
        let removed = r["removed"].as_str();
        if self
            .removed
            .as_deref()
            .zip(removed)
            .is_some_and(|(a, b)| a != b)
        {
            self.work = t
        }
        if let Some(s) = removed {
            self.removed = Some(s.into())
        }
        self.work = self.work.max(r["workAt"].as_u64().unwrap_or(0));
        if let (Some(s), Some(at)) = (r["response"].as_str(), r["responseAt"].as_u64())
            && self.response.as_deref() != Some(s)
        {
            self.latest = self.latest.max(at);
            self.response = Some(s.into());
        }
        self.latest = self
            .latest
            .max(self.work)
            .max(r["notesAt"].as_u64().unwrap_or(0));
        let waiting = r["waiting"] == true;
        let done = state == "done" && r["waiting"] == false && r["responseAt"].is_u64();
        let eligible =
            state == ORPHAN || (!waiting && (state == "working" || done) && r["wait"].is_null());
        if eligible && self.eligible == Some(false) {
            self.restart = t;
            if !self.unread {
                self.resumed = t
            }
        }
        self.unread = false;
        self.eligible = Some(eligible);
        if !eligible {
            return None;
        }
        let nudge = if w.nudged > self.resumed { w.nudged } else { 0 };
        let pending_nudge = nudge > 0 && self.work <= nudge;
        let quiet = if self.notices == 0 && !pending_nudge || done {
            self.latest
        } else {
            self.work
        }
        .max(self.resumed);
        if quiet > self.quiet {
            self.quiet = quiet;
            self.notices = 0;
            self.board = None;
            self.cmd_pause = 0;
            self.cmd_cpu = None;
        }
        if self.notices >= 2 {
            return (done && t >= self.last_notice.saturating_add(DAY)).then_some("daily");
        }
        let step = if state == "working" {
            CPU_STEP
        } else {
            CPU_STEP_ENDED
        };
        let mut unused = None;
        let paused_until = match (
            r["runningCommand"]["ageSeconds"].as_u64(),
            r["runningCommand"]["cpuMs"].as_u64(),
        ) {
            (Some(secs), Some(cpu)) => {
                let mut pids = BTreeMap::new();
                if let Some(map) = r["runningCommand"]["cpuPids"].as_object() {
                    for (k, val) in map.iter().take(64) {
                        if let (Ok(pid), Some(ms)) = (k.parse::<u32>(), val.as_u64())
                            && pid > 0
                        {
                            pids.insert(pid, ms);
                        }
                    }
                }
                let next = CmdCpu { total: cpu, pids };
                let progressed = match self.cmd_cpu.as_ref() {
                    None => {
                        if self.cmd_pause == 0 {
                            self.cmd_pause =
                                if cpu < step && secs.saturating_mul(1000) >= COMMAND_LIMIT {
                                    t.saturating_sub(COMMAND_LIMIT)
                                } else {
                                    t
                                };
                        }
                        true
                    }
                    Some(prev) => {
                        let used = if !next.pids.is_empty() && !prev.pids.is_empty() {
                            next.pids.iter().fold(0u64, |sum, (pid, &c)| {
                                let old = prev.pids.get(pid).copied().unwrap_or(0);
                                sum.saturating_add(c.saturating_sub(old))
                            })
                        } else {
                            next.total.saturating_sub(prev.total)
                        };
                        let grew = used >= step;
                        if grew {
                            self.cmd_pause = t;
                        }
                        grew || next.total < prev.total && next.pids.is_empty()
                    }
                };
                // Keep the old baseline so slow progress adds up across samples.
                if progressed {
                    self.cmd_cpu = Some(next);
                } else {
                    unused = Some(next);
                }
                self.cmd_pause.saturating_add(COMMAND_LIMIT)
            }
            (Some(secs), None) => {
                // Mixed-version remote host without cpuMs: keep bounded wall-clock fallback.
                if secs.saturating_mul(1000) < COMMAND_LIMIT {
                    if self.cmd_pause == 0 {
                        self.cmd_pause = t;
                    }
                    self.cmd_pause.saturating_add(COMMAND_LIMIT)
                } else {
                    0
                }
            }
            (None, _) => {
                // The worker's clock goes on from the ended command's last progress.
                self.restart = self.restart.max(self.cmd_pause);
                self.cmd_pause = 0;
                self.cmd_cpu = None;
                0
            }
        };
        let start = if self.latest == 0 {
            w.since
        } else {
            self.latest
        };
        let (deadline, action) = if self.notices == 1 || (!done && pending_nudge) {
            (
                self.last_notice
                    .max(if done { 0 } else { nudge })
                    .max(self.restart)
                    .saturating_add(STALL),
                "escalate",
            )
        } else {
            (
                start
                    .max(self.restart)
                    .saturating_add(if done { IDLE } else { STALL }),
                "nudge",
            )
        };
        if deadline.max(paused_until) > t {
            return None;
        }
        // Count command progress anew, so earlier use cannot delay the next notice.
        if unused.is_some() {
            self.cmd_cpu = unused;
        }
        Some(action)
    }
}
