//! Reads workflow runs, their jobs, pull requests and pushes with the login that `gh` already has.
use super::{
    Result,
    platform::{group, setting},
};
use crate::receive::{
    host,
    platform::{EVENT, EVENTS, JOBS},
    snapshot::{iso, millis, now, text},
};
use regex::Regex;
use serde_json::{Value, json};
use slop_core::api::process;
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    process::Command,
    sync::LazyLock,
    time::Duration,
};

static REPOSITORY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z0-9][A-Za-z0-9-]{0,38}/[A-Za-z0-9_-][A-Za-z0-9._-]{0,99}$").unwrap()
});

const HOUR: i64 = 3_600_000;
/// The most calls in any 60 minutes. It holds for every pace.
const HOURLY: usize = 1920;
/// The most calls in one round, 120 rounds an hour.
const ROUND: usize = 16;
/// The most job lists in one round.
const JOB_LISTS: usize = 10;
/// After so many job lists in a row without an answer, GitHub is away and the round ends.
const MISSES: usize = 2;
/// Other agents use the same login, so the last calls before the reset are theirs.
const RESERVE: i64 = 250;
/// After a longer pause between two readings nobody saw the events happen, so they are not shown.
const GAP: i64 = 120_000;
/// GitHub can list a thing this much later than its own time says.
const LATE: i64 = 120_000;
/// How long a finished job stays.
const FINISHED: i64 = 600_000;

pub(super) struct Reply {
    status: u16,
    etag: String,
    left: Option<i64>,
    reset: Option<i64>,
    body: Value,
}

/// The way to GitHub and the clock. The tests have their own.
pub(super) trait Source {
    fn now(&self) -> i64;
    fn get(&mut self, path: &str, etag: &str) -> Option<Reply>;
}

pub(super) struct Gh;

impl Source for Gh {
    fn now(&self) -> i64 {
        now()
    }
    /// `gh` ends with an error for an unchanged list too, so only its output counts. Its messages go nowhere.
    fn get(&mut self, path: &str, etag: &str) -> Option<Reply> {
        let mut command = Command::new("gh");
        command.args(["api", "--hostname", "github.com", "--method", "GET", "-i"]);
        if !etag.is_empty() {
            command.args(["-H", &format!("If-None-Match: {etag}")]);
        }
        for name in [
            "GH_DEBUG",
            "DEBUG",
            "GH_REPO",
            "GH_FORCE_TTY",
            "CREDENTIALS_DIRECTORY",
        ] {
            command.env_remove(name);
        }
        command
            .arg(path)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1");
        let out = process::run(&mut command, Duration::from_secs(10), 4 * 1024 * 1024).ok()?;
        reply(&out.stdout)
    }
}

fn reply(bytes: &[u8]) -> Option<Reply> {
    let mut rest = bytes;
    let mut line = || {
        let end = rest.iter().position(|b| *b == b'\n')?;
        let line = std::str::from_utf8(&rest[..end]).ok()?.trim_end();
        rest = &rest[end + 1..];
        Some(line)
    };
    let mut first = line()?.split_ascii_whitespace();
    if !first.next()?.starts_with("HTTP/") {
        return None;
    }
    let mut out = Reply {
        status: first.next()?.parse().ok()?,
        etag: String::new(),
        left: None,
        reset: None,
        body: Value::Null,
    };
    loop {
        let line = line()?;
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "etag" if value.len() <= 200 && value.bytes().all(|b| b.is_ascii_graphic()) => {
                out.etag = value.into()
            }
            "x-ratelimit-remaining" => out.left = value.parse().ok(),
            "x-ratelimit-reset" => out.reset = value.parse().ok(),
            _ => (),
        }
    }
    if out.status == 200 {
        out.body = serde_json::from_slice(rest).ok()?
    }
    Some(out)
}

enum Miss {
    /// Not asked, because the calls are used up.
    Skipped,
    /// No answer, as without a login or a network.
    Failed,
}

/// Counts the calls. GitHub counts runs and jobs apart from the rest, and says for each how many are left.
#[derive(Default)]
struct Budget {
    calls: VecDeque<i64>,
    paused: [i64; 2],
}

impl Budget {
    fn get(
        &mut self,
        source: &mut dyn Source,
        path: &str,
        etag: &str,
    ) -> std::result::Result<Reply, Miss> {
        let at = source.now();
        // repos/OWNER/NAME/actions, and a repository can have the name "actions" too.
        let runs = path.split('/').nth(3) == Some("actions");
        let paused = &mut self.paused[usize::from(!runs)];
        while self.calls.front().is_some_and(|t| *t <= at - HOUR) {
            self.calls.pop_front();
        }
        if at < *paused || self.calls.len() >= HOURLY {
            return Err(Miss::Skipped);
        }
        self.calls.push_back(at);
        let reply = source.get(path, etag).ok_or(Miss::Failed)?;
        if reply.left.is_some_and(|n| n < RESERVE) {
            let reset = reply.reset.unwrap_or(0).saturating_mul(1000);
            *paused = reset.clamp(at + 60_000, at + HOUR)
        } else if matches!(reply.status, 403 | 429) {
            // GitHub refuses too many calls in a short time without a low counter.
            *paused = at + 300_000
        }
        Ok(reply)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Runs,
    Pulls,
    Activity,
}
const KINDS: [(Kind, &str); 3] = [
    (Kind::Runs, "actions/runs?per_page=50"),
    (
        Kind::Pulls,
        "pulls?state=all&sort=updated&direction=desc&per_page=30",
    ),
    (Kind::Activity, "activity?per_page=50"),
];

/// Something that happened, by the time of GitHub.
struct Fact {
    id: String,
    kind: &'static str,
    time: i64,
    branch: String,
}

#[derive(Default)]
struct List {
    etag: String,
    read: Option<i64>,
    seen: HashSet<String>,
}

struct Repository {
    name: String,
    lists: [List; KINDS.len()],
}

/// A run whose jobs are followed.
#[derive(Default)]
struct Run {
    repository: usize,
    attempt: u64,
    etag: String,
    /// The jobs were complete at this time. A run that was there before the first reading has none yet.
    known: Option<i64>,
    /// The last try to read the jobs, also one without an answer.
    tried: Option<i64>,
    /// When the run was first seen as ended.
    ended: Option<i64>,
    listed: bool,
    /// The last reading had no open job.
    complete: bool,
    done: bool,
    jobs: Vec<(u64, &'static str, i64)>,
}

impl Run {
    /// Nobody asks for its jobs any more, and only those with an end stay.
    fn finish(&mut self) {
        self.done = true;
        self.jobs
            .retain(|(_, state, _)| matches!(*state, "passed" | "failed"))
    }
}

struct Runner {
    label: String,
    computer: String,
}

pub(super) struct Github {
    repositories: Vec<Repository>,
    runner: Option<Runner>,
    runs: BTreeMap<u64, Run>,
    events: Vec<Value>,
    budget: Budget,
}

/// How a run or a job ended. The rest never ran, or its end is not known.
fn outcome(v: &Value) -> Option<&'static str> {
    match text(v) {
        "success" | "neutral" => Some("passed"),
        "failure" | "timed_out" | "startup_failure" => Some("failed"),
        "cancelled" => Some("cancelled"),
        _ => None,
    }
}

fn facts(kind: Kind, body: &Value) -> Option<Vec<Fact>> {
    let rows = if kind == Kind::Runs {
        &body["workflow_runs"]
    } else {
        body
    };
    let mut out = Vec::new();
    for row in rows.as_array()? {
        let Some(id) = row["id"].as_u64() else {
            continue;
        };
        let mut add = |id: String, kind, time: &Value, branch: &str| {
            if let Some(time) = millis(time) {
                out.push(Fact {
                    id,
                    kind,
                    time,
                    branch: branch.into(),
                })
            }
        };
        match kind {
            Kind::Runs => {
                // The branch of a fork has nothing to do with a worker here.
                let own = row["head_repository"]["id"].is_u64()
                    && row["head_repository"]["id"] == row["repository"]["id"];
                let branch = if own { text(&row["head_branch"]) } else { "" };
                let ended = (row["status"] == "completed").then(|| outcome(&row["conclusion"]));
                let key = format!("run:{id}:{}", row["run_attempt"].as_u64().unwrap_or(1));
                if row["status"] == "in_progress" || matches!(ended, Some(Some(_))) {
                    add(
                        format!("{key}:started"),
                        "run started",
                        &row["updated_at"],
                        branch,
                    )
                }
                let kind = match ended.flatten() {
                    Some("passed") => "run passed",
                    Some("failed") => "run failed",
                    Some(_) => "run cancelled",
                    None => continue,
                };
                add(format!("{key}:ended"), kind, &row["updated_at"], branch)
            }
            Kind::Pulls => {
                let own = row["head"]["repo"]["id"].is_u64()
                    && row["head"]["repo"]["id"] == row["base"]["repo"]["id"];
                let branch = if own { text(&row["head"]["ref"]) } else { "" };
                add(
                    format!("pull:{id}:opened"),
                    "pull request",
                    &row["created_at"],
                    branch,
                );
                add(
                    format!("pull:{id}:merged"),
                    "merge",
                    &row["merged_at"],
                    branch,
                )
            }
            // The list also has the push that a merge makes. The pull request tells that one, with its branch.
            Kind::Activity => {
                if matches!(
                    text(&row["activity_type"]),
                    "push" | "force_push" | "branch_creation"
                ) && let Some(branch) = text(&row["ref"]).strip_prefix("refs/heads/")
                {
                    add(format!("push:{id}"), "push", &row["timestamp"], branch)
                }
            }
        }
    }
    Some(out)
}

impl Github {
    pub(super) fn new() -> Result<Option<Self>> {
        let names = setting("IKARUS_GITHUB_REPOSITORIES");
        let runner = group(["IKARUS_RUNNER_LABEL", "IKARUS_RUNNER_COMPUTER"])?;
        let Some(names) = names else {
            return if runner.is_some() {
                Err("runner without repositories".into())
            } else {
                Ok(None)
            };
        };
        let names: Vec<_> = names.split(',').collect();
        // Three lists each must leave calls for the jobs.
        if names.len() > 4
            || names
                .iter()
                .enumerate()
                .any(|(i, n)| !REPOSITORY.is_match(n) || names[..i].contains(n))
        {
            return Err("repositories".into());
        }
        let runner = match runner {
            Some([label, computer])
                if host(&computer)
                    && label.len() <= 100
                    && label.bytes().all(|b| b.is_ascii_graphic()) =>
            {
                Some(Runner { label, computer })
            }
            Some(_) => return Err("runner".into()),
            None => None,
        };
        Ok(Some(Self::with(&names, runner)))
    }

    fn with(names: &[&str], runner: Option<Runner>) -> Self {
        Self {
            repositories: names
                .iter()
                .map(|n| Repository {
                    name: (*n).into(),
                    lists: Default::default(),
                })
                .collect(),
            runner,
            runs: BTreeMap::new(),
            events: Vec::new(),
            budget: Budget::default(),
        }
    }

    /// One reading of everything, one call after the other.
    pub(super) fn round(&mut self, source: &mut dyn Source) {
        for r in 0..self.repositories.len() {
            for (l, (kind, query)) in KINDS.iter().enumerate() {
                let list = &self.repositories[r].lists[l];
                let path = format!("repos/{}/{query}", self.repositories[r].name);
                match self.budget.get(source, &path, &list.etag) {
                    Ok(reply) => self.list(r, l, *kind, reply, source.now()),
                    Err(Miss::Skipped) => (),
                    Err(Miss::Failed) => return,
                }
            }
        }
        if self.runner.is_some() {
            self.jobs(source)
        }
        let at = source.now();
        for run in self.runs.values_mut() {
            run.jobs.retain(|(_, state, end)| {
                !matches!(*state, "passed" | "failed") || at - end <= FINISHED
            })
        }
        self.runs.retain(|_, run| !run.done || !run.jobs.is_empty());
        self.events
            .retain(|e| millis(&e["at"]).is_some_and(|t| at - t <= EVENT));
    }

    fn list(&mut self, r: usize, l: usize, kind: Kind, reply: Reply, at: i64) {
        let list = &mut self.repositories[r].lists[l];
        let before = list.read.filter(|t| at - t <= GAP);
        if reply.status == 304 {
            list.read = Some(at);
            return;
        }
        let Some(facts) = (reply.status == 200)
            .then(|| facts(kind, &reply.body))
            .flatten()
        else {
            return;
        };
        list.read = Some(at);
        list.etag = reply.etag;
        let mut new = HashSet::new();
        let seen = facts.iter().map(|f| f.id.clone()).collect();
        for fact in facts {
            // The first list after a gap only says what is there.
            if !list.seen.contains(&fact.id)
                && before.is_some_and(|t| fact.time >= t - LATE)
                && !self.events.iter().any(|e| e["id"] == fact.id.as_str())
            {
                self.events
                    .push(json!({"id":fact.id,"kind":fact.kind,"at":iso(at),"branch":fact.branch}));
                new.insert(fact.id);
            }
        }
        let extra = self.events.len().saturating_sub(EVENTS);
        self.events.drain(..extra);
        list.seen = seen;
        if kind == Kind::Runs && self.runner.is_some() {
            self.follow(r, &reply.body, before, &new, at)
        }
    }

    /// Notes which runs of a repository are open, and which ones have ended since the last reading.
    fn follow(
        &mut self,
        r: usize,
        body: &Value,
        before: Option<i64>,
        new: &HashSet<String>,
        at: i64,
    ) {
        for run in self.runs.values_mut().filter(|run| run.repository == r) {
            run.listed = false
        }
        for row in body["workflow_runs"].as_array().into_iter().flatten() {
            let Some(id) = row["id"].as_u64() else {
                continue;
            };
            let open = row["status"] != "completed";
            let attempt = row["run_attempt"].as_u64().unwrap_or(1);
            // A short run can start and end between two readings, and so can another try of an ended run.
            let ended = new.contains(&format!("run:{id}:{attempt}:ended"));
            if !open && !ended && !self.runs.contains_key(&id) {
                continue;
            }
            let run = self.runs.entry(id).or_insert_with(|| Run {
                repository: r,
                attempt,
                known: before,
                ..Run::default()
            });
            run.listed = true;
            if run.attempt != attempt {
                // The jobs of the last try say nothing about this one.
                *run = Run {
                    repository: r,
                    attempt,
                    known: before,
                    listed: true,
                    ..Run::default()
                }
            } else if run.done && (open || ended) {
                run.known = before;
                run.ended = None;
                run.done = false
            }
            if open {
                run.ended = None
            } else {
                run.ended.get_or_insert(at);
            }
        }
    }

    /// Reads the jobs of the open runs, the one with the oldest try first, and those of an ended run once more.
    /// A run that never answers goes to the end like any other, so it cannot hold back the runs after it.
    fn jobs(&mut self, source: &mut dyn Source) {
        let at = source.now();
        // An ended run is over after ten minutes, also when its turn has not come.
        for run in self.runs.values_mut() {
            if run.ended.is_some_and(|end| at - end > FINISHED) {
                run.finish()
            }
        }
        let mut open: Vec<_> = self
            .runs
            .iter()
            .filter(|(_, run)| !run.done)
            .map(|(id, run)| (run.tried, *id))
            .collect();
        open.sort_unstable();
        let limit = JOB_LISTS.min(ROUND - KINDS.len() * self.repositories.len());
        let mut misses = 0;
        for (_, id) in open.into_iter().take(limit) {
            if misses == MISSES {
                return;
            }
            let Some(run) = self.runs.get_mut(&id) else {
                continue;
            };
            let path = format!(
                "repos/{}/actions/runs/{id}/jobs?per_page=100",
                self.repositories[run.repository].name
            );
            let reply = match self.budget.get(source, &path, &run.etag) {
                Ok(reply) => Some(reply),
                Err(Miss::Skipped) => continue,
                Err(Miss::Failed) => None,
            };
            misses = if reply.is_some() { 0 } else { misses + 1 };
            let at = source.now();
            run.tried = Some(at);
            let (status, etag, body) = reply.map_or((0, String::new(), Value::Null), |r| {
                (r.status, r.etag, r.body)
            });
            match (status, body["jobs"].as_array()) {
                (304, _) => run.known = Some(at),
                (200, Some(rows)) => {
                    let label = self.runner.as_ref().map(|r| r.label.as_str());
                    run.known = Some(at);
                    run.etag = etag;
                    run.complete = rows.iter().all(|j| j["status"] == "completed");
                    run.jobs = rows.iter().filter_map(|j| job(j, label?)).collect()
                }
                // A deleted run has no jobs.
                (404, _) => {
                    self.runs.remove(&id);
                    continue;
                }
                // Nobody can say any more what became of a run that is off the list and unreadable.
                _ if !run.listed && run.known.is_none_or(|t| at - t > FINISHED) => {
                    self.runs.remove(&id);
                    continue;
                }
                _ => (),
            }
            let over = match run.ended {
                // GitHub can end a run a little before its last job.
                Some(end) => run.complete || at - end > FINISHED,
                // An open run can fall off the list of the newest runs.
                None => run.complete && !run.listed,
            };
            if over {
                run.finish()
            }
        }
    }

    pub(super) fn block(&self, at: i64) -> Value {
        let oldest =
            |lists: &mut dyn Iterator<Item = Option<i64>>| lists.min().flatten().and_then(iso);
        let every = self.repositories.iter().flat_map(|r| &r.lists);
        let mut out = json!({"events":self.events,
            "services":[{"id":"github","sampledAt":oldest(&mut every.map(|l| l.read))}]});
        if let Some(runner) = &self.runner {
            // One unread run makes the whole list unsure.
            let lists = self.repositories.iter().map(|r| r.lists[0].read);
            let runs = self.runs.values().filter(|r| !r.done).map(|r| r.known);
            let order = |state| {
                ["running", "queued", "failed", "passed"]
                    .iter()
                    .position(|s| *s == state)
            };
            let mut jobs: Vec<_> = self
                .runs
                .values()
                .flat_map(|run| &run.jobs)
                .filter(|(_, state, end)| {
                    !matches!(*state, "passed" | "failed") || at - end <= FINISHED
                })
                .collect();
            jobs.sort_by_key(|(id, state, end)| (order(*state), -end, *id));
            let jobs: Vec<_> = jobs
                .into_iter()
                .take(JOBS)
                .map(|(id, state, _)| json!({"id":id.to_string(),"state":state}))
                .collect();
            out["ci"] = json!({"computer":runner.computer,"sampledAt":oldest(&mut lists.chain(runs)),"jobs":jobs})
        }
        out
    }
}

/// A job on our runner. Skipped and cancelled jobs and those on other machines are left out.
fn job(j: &Value, label: &str) -> Option<(u64, &'static str, i64)> {
    if !j["labels"].as_array()?.iter().any(|l| l == label) {
        return None;
    }
    let state = match text(&j["status"]) {
        "completed" => outcome(&j["conclusion"]).filter(|s| *s != "cancelled")?,
        "in_progress" => "running",
        "queued" | "waiting" | "pending" | "requested" => "queued",
        _ => return None,
    };
    let end = millis(&j["completed_at"]);
    if j["status"] == "completed" && end.is_none() {
        return None;
    }
    Some((j["id"].as_u64()?, state, end.unwrap_or(0)))
}

#[cfg(test)]
mod tests;
