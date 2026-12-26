use super::{
    MINUTE, ORPHAN, SIGNED_OUT,
    ci::{Action as CiAction, Provider, Run as CiRun, RunState, Target as CiTarget},
    command::{PR_CHECKS, REVIEW, RUN_WATCH, is_wait},
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
const STALL: u64 = 15 * MINUTE;
const ENDED: u64 = 5 * MINUTE;
const COMMAND_LIMIT: u64 = 20 * MINUTE;
const CI_STALL: u64 = 10 * MINUTE;
const IDLE: u64 = 20 * MINUTE;
const WAIT: u64 = 120 * MINUTE;
const DAY: u64 = 24 * 60 * MINUTE;
// One more reminder follows the last one after this time, then none.
const LATE: u64 = 8 * 60 * MINUTE;
const TOLD: usize = 20;

static LOOK_AGAIN: LazyLock<Regex> = LazyLock::new(|| {
    let date = r"[0-9]{4}-[0-9]{2}-[0-9]{2}";
    let clock = r"([01][0-9]|2[0-3]):([0-5][0-9])";
    Regex::new(&format!(
        r"[Ll]ook again .*?\b(?:({date})T{clock}Z|(?:({date}|[0-9]{{1,2}} [A-Za-z]{{3}}) )?{clock} UTC)\b"
    )).unwrap()
});

fn wait_date(text: &str, written: u64) -> Option<time::Date> {
    use time::{Date, OffsetDateTime, format_description};
    if !text.contains(' ') {
        return Date::parse(text, &format_description::well_known::Iso8601::DEFAULT).ok();
    }
    let today = OffsetDateTime::from_unix_timestamp_nanos(i128::from(written) * 1_000_000)
        .ok()?
        .date();
    let short =
        format_description::parse_borrowed::<2>("[day padding:none] [month repr:short] [year]")
            .unwrap();
    let date = Date::parse(&format!("{text} {}", today.year()), &short).ok()?;
    // Keep recent past dates due, but roll over when next year's date is closer.
    if let Ok(next) = date.replace_year(today.year() + 1)
        && next - today < today - date
    {
        return Some(next);
    }
    Some(date)
}

fn look_again(line: &str, written: u64, saved: Option<u64>) -> u64 {
    let Some(at) = LOOK_AGAIN.captures(line) else {
        return saved.unwrap_or(written + WAIT);
    };
    let i = if at.get(1).is_some() { 1 } else { 4 };
    let number = |i: usize| at[i].parse::<u64>().unwrap_or(0);
    let clock = (number(i + 1) * 60 + number(i + 2)) * MINUTE;
    let today = written / DAY * DAY;
    let time = today + clock;
    let next = if time + MINUTE > written {
        time
    } else {
        time + DAY
    };
    // Repair an old clock-only deadline, but never restart a wait after an unrelated notes edit.
    let old = if i == 1 { written + WAIT } else { next };
    if let Some(due) = saved
        && due != old
    {
        return due;
    }
    if let Some(date) = at.get(i).and_then(|m| wait_date(m.as_str(), written)) {
        let midnight = date.midnight().assume_utc().unix_timestamp().max(0) as u64 * 1000;
        if midnight <= today + 14 * DAY {
            return midnight + clock;
        }
    }
    next
}

fn limit(command: &str) -> u64 {
    match command {
        // The reviewer itself stops after 30 minutes.
        REVIEW => 35 * MINUTE,
        PR_CHECKS | RUN_WATCH => 60 * MINUTE,
        _ => COMMAND_LIMIT,
    }
}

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
        self.same_place(row) && row["session"] == self.session
    }
    pub fn same_place(&self, row: &Value) -> bool {
        row["workspace"] == self.workspace && row["host"] == self.host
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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Wait {
    line: String,
    due: u64,
    sent: bool,
    #[serde(default)]
    sent_at: u64,
    #[serde(default)]
    last: bool,
}

/// The pull requests whose merge the worker knows from the watch, and the mail that has no answer yet.
// A test or build that runs shows that the worker goes on. A bare wait and a forgotten server do not.
fn busy(command: &Value) -> bool {
    let name = command["name"].as_str().unwrap_or("");
    command == "unknown"
        || !is_wait(name)
            && name != "sleep"
            && command["ageSeconds"]
                .as_u64()
                .is_some_and(|s| s.saturating_mul(1000) < LATE)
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
    // Older releases keep their board receipt here. It ends with its stall, so a rollback cannot reuse it.
    board: Option<Value>,
    ci: CiState,
    cmd_pause: u64,
    #[serde(skip)]
    cmd_cpu: Option<CmdCpu>,
    #[serde(skip)]
    lost: bool,
    // Orca showed the worker at work or its notes named a wait, so it is not finished.
    #[serde(skip)]
    active: bool,
    #[serde(skip)]
    wait: Option<Wait>,
    #[serde(skip)]
    told: Vec<String>,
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
        p.lost = row["lost"] == true;
        p.active = row["active"] == true;
        p.keep_wait(Some(row));
        Ok(p)
    }
    pub fn keep_wait(&mut self, row: Option<&Value>) {
        let Some(row) = row else { return };
        if self.wait.is_none() {
            self.wait = serde_json::from_value(row["wait"].clone()).ok();
        }
        if self.told.is_empty() {
            self.told = serde_json::from_value(row["told"].clone()).unwrap_or_default();
        }
    }
    pub fn told(&self, pull: &str) -> bool {
        self.told.iter().any(|p| p == pull)
    }
    pub fn mailed(&mut self, pull: &str) {
        if !self.told(pull) {
            self.told.push(pull.into());
        }
        let extra = self.told.len().saturating_sub(TOLD);
        self.told.drain(..extra);
    }
    pub fn wait(&mut self, w: &Member, r: &Value, t: u64) -> Option<Value> {
        // The stall clock already covers a lost agent.
        if r["activityRead"] != true || r["state"] == ORPHAN {
            return None;
        }
        if r["waiting"] == false {
            self.wait = None;
        }
        let line = r["waitingOn"].as_str()?;
        let written = r["notesAt"].as_u64().unwrap_or(t);
        if let Some(wait) = &mut self.wait
            && wait.line == line
        {
            if !wait.sent && r["notesAt"].is_u64() {
                wait.due = look_again(line, written, Some(wait.due));
            }
        } else {
            self.wait = Some(Wait {
                line: line.into(),
                due: look_again(line, written, None),
                sent: false,
                sent_at: 0,
                last: false,
            });
        }
        let wait = self.wait.as_mut()?;
        let mut item = w.item("wait-over");
        item["waitingOn"] = line.into();
        if wait.sent {
            // An older release saved no time.
            if wait.sent_at == 0 {
                wait.sent_at = t
            }
            let from = wait.sent_at.max(r["workAt"].as_u64().unwrap_or(0));
            if wait.last || from.saturating_add(LATE) > t || busy(&r["runningCommand"]) {
                return None;
            }
            item["last"] = true.into();
        } else if wait.due > t {
            return None;
        }
        Some(item)
    }
    pub fn waits_on(&self, line: &Value) -> bool {
        self.wait.as_ref().is_some_and(|wait| *line == wait.line)
    }
    pub fn has_stall_notice(&self) -> bool {
        self.notices > 0
    }
    /// Whether the next stall reminder is the last one.
    pub fn last_stall(&self) -> bool {
        self.notices >= 2
    }
    pub fn clear_stall(&mut self, t: u64) {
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
        if self.lost {
            out["lost"] = true.into();
        }
        if self.active {
            out["active"] = true.into();
        }
        if let Some(ref wait) = self.wait {
            out["wait"] = json!(wait);
        }
        if !self.told.is_empty() {
            out["told"] = json!(self.told);
        }
        out
    }
    pub fn sent(&mut self, review: &str, t: u64) {
        match review {
            "redispatch" => self.offered = self.turn.clone(),
            "over-limit" => self.limited = true,
            "count-unknown" => self.uncounted = -1,
            // The record of the host in stalls.json marks a sign-in.
            "ci-stalled" | SIGNED_OUT => {}
            "wait-over" => {
                if let Some(wait) = self.wait.as_mut() {
                    wait.last = wait.sent;
                    wait.sent = true;
                    wait.sent_at = t;
                }
            }
            _ => {
                self.notices = match review {
                    "nudge" => 1,
                    _ if self.notices >= 2 => 3,
                    _ => 2,
                };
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

    pub fn clear_unsent(&mut self, head: &str, action: CiAction, t: u64) -> bool {
        if self.ci.head != head {
            return false;
        }
        let Some(track) = self.ci.runs.get_mut(&action.id()) else {
            return false;
        };
        match action {
            CiAction::Cancel(_)
                if track.cancelled_at == Some(t) && track.restarted_at.is_none() =>
            {
                track.cancelled_at = None
            }
            CiAction::Rerun(_) if track.restarted_at == Some(t) => track.restarted_at = None,
            _ => return false,
        }
        if *track == CiRunTrack::default() {
            self.ci.runs.remove(&action.id());
        }
        true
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
        // A lost agent keeps its last value.
        if waiting || state == "working" {
            self.active = true
        } else if done {
            self.active = false
        }
        let eligible =
            state == ORPHAN || (!waiting && (state == "working" || done) && r["wait"].is_null());
        if eligible && self.eligible == Some(false) {
            self.restart = t;
            if !self.unread {
                self.resumed = t
            }
        }
        // The loss or return of an agent starts its own window. An agent never seen counts from the arming.
        let lost = state == ORPHAN && !w.session.is_empty();
        if lost != self.lost {
            let from = if self.eligible.is_some() { t } else { w.since };
            self.restart = from;
            self.resumed = from;
        }
        self.lost = lost;
        self.unread = false;
        self.eligible = Some(eligible);
        if !eligible {
            return None;
        }
        // Files and processes that outlive a lost agent are no sign of its work.
        let command = if lost {
            &Value::Null
        } else {
            &r["runningCommand"]
        };
        let age = command["ageSeconds"].as_u64();
        let started = age.map_or(0, |s| t.saturating_sub(s.saturating_mul(1000)));
        let mut nudge = if w.nudged > self.resumed { w.nudged } else { 0 };
        let mut pending_nudge = nudge > 0 && self.work <= nudge;
        // A command that started after the last wake is new work.
        if (self.notices > 0 || pending_nudge) && started > self.last_notice.max(nudge) {
            self.resumed = self.resumed.max(started);
            self.restart = self.restart.max(started);
            nudge = 0;
            pending_nudge = false;
        }
        let quiet = if lost {
            0
        } else if self.notices == 0 && !pending_nudge || done {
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
        if self.notices > 2 || self.notices == 2 && !self.active {
            return None;
        }
        let cmd_active = match (age, command["cpuMs"].as_u64()) {
            (Some(_), Some(cpu)) => {
                let mut pids = BTreeMap::new();
                if let Some(map) = command["cpuPids"].as_object() {
                    for (k, val) in map.iter().take(64) {
                        if let (Ok(pid), Some(ms)) = (k.parse::<u32>(), val.as_u64())
                            && pid > 0
                        {
                            pids.insert(pid, ms);
                        }
                    }
                }
                let next = CmdCpu { total: cpu, pids };
                match self.cmd_cpu.as_ref() {
                    // Without processor time the command shows no progress after its start.
                    None if cpu > 0 && self.cmd_pause == 0 => self.cmd_pause = t,
                    None => {}
                    Some(prev) => {
                        let grew = if !next.pids.is_empty() && !prev.pids.is_empty() {
                            next.pids.iter().any(|(pid, &c)| match prev.pids.get(pid) {
                                Some(&old) => c > old,
                                None => c > 0,
                            })
                        } else {
                            next.total > prev.total
                        };
                        if grew {
                            self.cmd_pause = t;
                        }
                    }
                }
                self.cmd_cpu = Some(next);
                // A command's clock never starts before the command, and a known wait may stay quiet for its own limit.
                let allowed = limit(command["name"].as_str().unwrap_or(""));
                self.cmd_pause = self
                    .cmd_pause
                    .max(t.min(started.saturating_add(allowed - COMMAND_LIMIT)));
                t < self.cmd_pause.saturating_add(COMMAND_LIMIT)
            }
            (Some(secs), None) => {
                // Mixed-version remote host without cpuMs: keep bounded wall-clock fallback.
                if self.cmd_pause == 0 {
                    self.cmd_pause = started
                }
                secs.saturating_mul(1000) < COMMAND_LIMIT
                    && t < self.cmd_pause.saturating_add(COMMAND_LIMIT)
            }
            // A failed process read neither ends nor renews a command.
            (None, _) if command == "unknown" => {
                t < self.cmd_pause.saturating_add(COMMAND_LIMIT) && self.cmd_pause > 0
            }
            (None, _) => {
                if self.cmd_pause > 0 && state == "working" && r["turnEnded"] != true {
                    self.restart = t
                }
                self.cmd_pause = 0;
                self.cmd_cpu = None;
                false
            }
        };
        let start = if lost || self.latest == 0 {
            w.since
        } else {
            self.latest
        };
        let ended = lost && r["waiting"] == false && r["ended"] == true;
        let (deadline, action) = if self.notices == 2 {
            (self.last_notice.saturating_add(LATE), "still-stalled")
        } else if self.notices == 1 || (!done && pending_nudge) {
            (
                self.last_notice
                    .max(if done { 0 } else { nudge })
                    .max(self.restart)
                    .saturating_add(STALL),
                "still-stalled",
            )
        } else {
            let window = match (ended, done) {
                (true, _) => ENDED,
                (_, true) => IDLE,
                _ => STALL,
            };
            (start.max(self.restart).saturating_add(window), "nudge")
        };
        if deadline > t || cmd_active {
            return None;
        }
        Some(action)
    }
}
