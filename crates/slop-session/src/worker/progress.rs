use super::{MINUTE, ORPHAN};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
const STALL: u64 = 15 * MINUTE;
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
}

impl Progress {
    pub fn last_wake(&self) -> u64 {
        self.last_notice
    }
    pub fn record(&self, w: &Member) -> Value {
        json!({"host":w.host,"workspace":w.workspace,"session":w.session,
            "stall":[self.latest,self.work,self.response,self.notices,self.last_notice,self.eligible,self.restart,self.resumed,self.unread,self.quiet,
            self.since,self.removed,self.turn,self.offered,self.limited,self.uncounted,self.board]})
    }
    pub fn sent(&mut self, review: &str, t: u64) {
        match review {
            "redispatch" => self.offered = self.turn.clone(),
            "over-limit" => self.limited = true,
            "count-unknown" => self.uncounted = -1,
            _ => {
                self.notices = if review == "nudge" { 1 } else { 2 };
                self.last_notice = t
            }
        }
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
