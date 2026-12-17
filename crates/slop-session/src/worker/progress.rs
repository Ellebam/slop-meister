use super::{
    MINUTE, ORPHAN,
    ci::{Action as CiAction, Provider, Run as CiRun, RunState, Target as CiTarget},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
const STALL: u64 = 15 * MINUTE;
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

// Existing watchers store fields in declaration order. Append only.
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
}

impl Progress {
    pub fn last_wake(&self) -> u64 {
        self.last_notice
    }
    pub fn record(&self, w: &Member) -> Value {
        json!({"host":w.host,"workspace":w.workspace,"session":w.session,
            "stall":[self.latest,self.work,self.response,self.notices,self.last_notice,self.eligible,self.restart,self.resumed,self.unread,self.quiet,
            self.since,self.removed,self.turn,self.offered,self.limited,self.uncounted,self.board,self.ci]})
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
    /// Clear a pending cancellation only when preflight proved no POST /cancel was sent.
    pub fn clear_unsent_cancel(&mut self, head: &str, run_id: u64) {
        if self.ci.head != head {
            return;
        }
        if let Some(track) = self.ci.runs.get_mut(&run_id)
            && track.restarted_at.is_none()
        {
            track.cancelled_at = None;
            if !track.alerted {
                self.ci.runs.remove(&run_id);
            }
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
        self.ci.runs.retain(|id, _| seen.contains(id));

        let mut stalled_now = Vec::new();
        let mut alert_runs = Vec::new();
        let mut need_alert = false;
        let mut preserve_due = false;

        for run in runs {
            match run.state {
                RunState::Unknown => {
                    if let Some(track) = self.ci.runs.get(&run.id) {
                        if track.alerted {
                            preserve_due = true;
                        }
                        if track.cancelled_at.is_some() && track.restarted_at.is_none() {
                            out.fast_tick = true;
                        }
                    }
                }
                RunState::Cancelling => {
                    if let Some(track) = self.ci.runs.get(&run.id) {
                        if track.alerted {
                            preserve_due = true;
                        }
                        if let Some(cat) = track.cancelled_at
                            && track.restarted_at.is_none()
                        {
                            if t >= cat.saturating_add(CI_STALL) {
                                stalled_now.push(json!({
                                    "id": run.id,
                                    "url": run.url,
                                    "attempt": run.attempt,
                                    "reason": "cancel-stalled",
                                }));
                                alert_runs.push(run.id);
                                if !track.alerted {
                                    need_alert = true;
                                }
                            } else {
                                out.fast_tick = true;
                            }
                        }
                    }
                }
                RunState::ActiveOrOther => {
                    if let Some(track) = self.ci.runs.get(&run.id)
                        && let Some(cat) = track.cancelled_at
                        && track.restarted_at.is_none()
                        && run.attempt == 1
                        && t < cat.saturating_add(CI_STALL)
                    {
                        out.fast_tick = true;
                    } else {
                        self.ci.runs.remove(&run.id);
                    }
                }
                RunState::Cancelled => {
                    let Some(track) = self.ci.runs.get_mut(&run.id) else {
                        continue;
                    };
                    if track.cancelled_at.is_none() {
                        continue;
                    }
                    if track.restarted_at.is_none() && run.attempt == 1 && target.can_restart() {
                        track.restarted_at = Some(t);
                        out.actions.push(CiAction::Rerun {
                            target: target.clone(),
                            run_id: run.id,
                        });
                    } else if let Some(rat) = track.restarted_at
                        && run.attempt == 1
                        && t >= rat.saturating_add(CI_STALL)
                    {
                        stalled_now.push(json!({
                            "id": run.id,
                            "url": run.url,
                            "attempt": run.attempt,
                            "reason": "restart-failed",
                        }));
                        alert_runs.push(run.id);
                        if !track.alerted {
                            need_alert = true;
                        }
                    }
                }
                RunState::QueuedUnstarted => {
                    if let Some(track) = self.ci.runs.get(&run.id) {
                        if let Some(rat) = track.restarted_at {
                            let start = rat.max(run.queued_at);
                            if t >= start.saturating_add(CI_STALL) {
                                stalled_now.push(json!({
                                    "id": run.id,
                                    "url": run.url,
                                    "attempt": run.attempt,
                                    "reason": "restarted-stalled",
                                }));
                                alert_runs.push(run.id);
                                if !track.alerted {
                                    need_alert = true;
                                }
                            }
                            continue;
                        }
                        if let Some(cat) = track.cancelled_at {
                            if t >= cat.saturating_add(CI_STALL) {
                                stalled_now.push(json!({
                                    "id": run.id,
                                    "url": run.url,
                                    "attempt": run.attempt,
                                    "reason": "cancel-stalled",
                                }));
                                alert_runs.push(run.id);
                                if !track.alerted {
                                    need_alert = true;
                                }
                            } else {
                                out.fast_tick = true;
                            }
                            continue;
                        }
                    }
                    if t < run.queued_at.saturating_add(CI_STALL) {
                        continue;
                    }
                    if target.can_restart() && run.attempt == 1 {
                        let track = self.ci.runs.entry(run.id).or_default();
                        track.cancelled_at = Some(t);
                        out.actions.push(CiAction::Cancel {
                            target: target.clone(),
                            run_id: run.id,
                        });
                        out.fast_tick = true;
                    } else {
                        let reason = if target.provider == Provider::Gitlab {
                            "gitlab"
                        } else if !target.shipping {
                            "shipping-denied"
                        } else {
                            "already-restarted"
                        };
                        let track = self.ci.runs.entry(run.id).or_default();
                        stalled_now.push(json!({
                            "id": run.id,
                            "url": run.url,
                            "attempt": run.attempt,
                            "reason": reason,
                        }));
                        alert_runs.push(run.id);
                        if !track.alerted {
                            need_alert = true;
                        }
                    }
                }
            }
        }

        if need_alert {
            let mut item = w.item("ci-stalled");
            item["head"] = target.head.clone().into();
            item["branch"] = target.branch.clone().into();
            item["runs"] = Value::Array(stalled_now);
            out.alert = Some(item);
            out.alert_runs = alert_runs;
        } else if stalled_now.is_empty() && !preserve_due && had_alerted {
            out.clear_due = true;
        }
        out
    }

    pub fn review(&mut self, w: &Member, r: &Value, t: u64) -> Option<Value> {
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
        let done = state == "done" && r["waiting"] == false && r["responseAt"].is_u64();
        let eligible = state == ORPHAN || ((state == "working" || done) && r["wait"].is_null());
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
        let quiet = if self.notices == 0 && nudge == 0 || done {
            self.latest
        } else {
            self.work
        }
        .max(self.resumed);
        if quiet > self.quiet {
            self.quiet = quiet;
            self.notices = 0;
            self.board = None;
        }
        if self.notices >= 2 {
            return (done && t >= self.last_notice.saturating_add(DAY)).then_some("daily");
        }
        let start = if self.latest == 0 {
            w.since
        } else {
            self.latest
        };
        let (deadline, action) = if self.notices == 1 || nudge > 0 && self.work <= nudge {
            (
                self.last_notice
                    .max(nudge)
                    .max(self.restart)
                    .saturating_add(STALL),
                "escalate",
            )
        } else {
            let last = if nudge > 0 && !done { self.work } else { start };
            (
                last.max(self.restart)
                    .saturating_add(if done { IDLE } else { STALL }),
                "nudge",
            )
        };
        (deadline <= t).then_some(action)
    }
}
