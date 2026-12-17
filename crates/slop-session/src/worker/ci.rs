use regex::Regex;
use serde_json::Value;
use slop_core::api::{process, validate};
use std::{
    process::Command,
    sync::LazyLock,
    time::{Duration, Instant},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

static HOST_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[a-z0-9][a-z0-9.-]*$").unwrap());
static PATH_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Za-z0-9_.-]+$").unwrap());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Provider {
    Github,
    Gitlab,
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitlab => "gitlab",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "github" => Some(Self::Github),
            "gitlab" => Some(Self::Gitlab),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub provider: Provider,
    pub host: String,
    pub project: String,
    pub branch: String,
    pub head: String,
    pub shipping: bool,
}

impl Target {
    pub fn can_restart(&self) -> bool {
        self.provider == Provider::Github && self.shipping
    }

    pub fn from_value(v: &Value) -> Option<Self> {
        let provider = Provider::parse(v["provider"].as_str()?)?;
        let host = v["host"].as_str()?.to_ascii_lowercase();
        let project = v["project"].as_str()?;
        let branch = v["branch"].as_str()?;
        let head = v["head"].as_str()?;
        let shipping = v["shipping"].as_bool()?;
        if !valid_host_project(provider, &host, project)
            || !valid_branch(branch)
            || !validate::is_git_sha(head)
        {
            return None;
        }
        Some(Self {
            provider,
            host,
            project: project.into(),
            branch: branch.into(),
            head: head.into(),
            shipping,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RunState {
    QueuedUnstarted,
    Cancelling,
    Cancelled,
    Unknown,
    ActiveOrOther,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Run {
    pub id: u64,
    pub attempt: u64,
    pub state: RunState,
    pub queued_at: u64,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    SentOrUncertain,
    NotSent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Cancel { target: Target, run_id: u64 },
    Rerun { target: Target, run_id: u64 },
}

fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 256
        && !branch.starts_with('-')
        && !branch.contains("..")
        && !branch.chars().any(char::is_control)
}

fn valid_host_project(provider: Provider, host: &str, project: &str) -> bool {
    if !HOST_NAME.is_match(host)
        || host == "dev.azure.com"
        || host == "ssh.dev.azure.com"
        || host.ends_with(".visualstudio.com")
    {
        return false;
    }
    let parts: Vec<&str> = project.split('/').collect();
    if parts.len() < 2
        || parts
            .iter()
            .any(|p| matches!(*p, "" | "." | "..") || !PATH_NAME.is_match(p))
    {
        return false;
    }
    match provider {
        Provider::Github => host == "github.com" && parts.len() == 2,
        Provider::Gitlab => host != "github.com",
    }
}

pub(crate) fn parse_remote(remote: &str) -> Option<(&'static str, String, String)> {
    if remote.chars().any(char::is_control) || remote.contains(['#', '?']) {
        return None;
    }
    let url = if let Some(tail) = remote.strip_prefix("git@") {
        if tail.contains('@') {
            return None;
        }
        tail.replacen(':', "/", 1)
    } else {
        let tail = remote.strip_prefix("https://")?;
        let (authority, _) = tail.split_once('/')?;
        if authority.contains('@') {
            return None;
        }
        tail.to_owned()
    };
    let (host, path) = url.split_once('/')?;
    let host = host.to_ascii_lowercase();
    let project = path.strip_suffix(".git").unwrap_or(path);
    let provider = if host == "github.com" {
        Provider::Github
    } else {
        Provider::Gitlab
    };
    valid_host_project(provider, &host, project).then(|| (provider.as_str(), host, project.into()))
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(super) fn parse_rfc3339_ms(v: &Value) -> Option<u64> {
    let s = v.as_str()?;
    let dt = OffsetDateTime::parse(s, &Rfc3339).ok()?;
    let ms = dt.unix_timestamp_nanos() / 1_000_000;
    u64::try_from(ms).ok()
}

fn api(target: &Target, method: &str, path: &str, deadline: Instant) -> Result<Value, String> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or("ci probe timed out")?;
    let bin = match target.provider {
        Provider::Github => "gh",
        Provider::Gitlab => "glab",
    };
    let mut cmd = Command::new(bin);
    cmd.args(["api", "--hostname", &target.host, "--method", method, path])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GLAB_PROMPT_DISABLED", "1");
    let out = process::run(&mut cmd, remaining.min(Duration::from_secs(10)), 8 << 20)
        .map_err(|_| "ci command failed")?;
    if out.code != 0 {
        return Err("ci api error".into());
    }
    let text = String::from_utf8(out.stdout).map_err(|_| "invalid ci response")?;
    let trimmed = text.trim();
    if trimmed.is_empty() && method == "POST" {
        return Ok(Value::Null);
    }
    serde_json::from_str(trimmed).map_err(|_| "invalid ci json".into())
}

pub(super) fn github_matches(target: &Target, run: &Value) -> bool {
    run["id"].as_u64().is_some_and(|n| n > 0)
        && run["head_branch"].as_str() == Some(target.branch.as_str())
        && run["head_sha"].as_str() == Some(target.head.as_str())
        && run["repository"]["full_name"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(&target.project))
        && run["head_repository"]["full_name"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(&target.project))
}

fn github_job_unstarted(j: &Value) -> bool {
    (j["runner_id"].is_null() || j["runner_id"].as_u64() == Some(0))
        && (j["runner_name"].is_null() || j["runner_name"].as_str() == Some(""))
        && (j["steps"].is_null() || j["steps"].as_array().is_some_and(Vec::is_empty))
}

/// On GitHub Actions, queued jobs that never start can still have `started_at == created_at`.
/// Check status, runner assignment, and steps instead of `started_at`.
/// Distinguish transient/truncated replies (`Unknown`) and mid-cancel jobs (`Cancelling`)
/// from genuinely started jobs (`ActiveOrOther`).
pub(super) fn github_jobs_state(reply: &Value) -> RunState {
    let Some(jobs) = reply["jobs"].as_array() else {
        return RunState::Unknown;
    };
    let Some(total) = reply["total_count"].as_u64() else {
        return RunState::Unknown;
    };
    if total as usize > jobs.len() {
        return RunState::Unknown;
    }
    let mut saw_queued = false;
    let mut saw_cancelled = false;
    for j in jobs {
        if !github_job_unstarted(j) {
            return RunState::ActiveOrOther;
        }
        match j["status"].as_str() {
            Some("queued") => saw_queued = true,
            Some("completed") if j["conclusion"].as_str() == Some("cancelled") => {
                saw_cancelled = true;
            }
            Some("completed") if j["conclusion"].as_str() == Some("skipped") => {}
            _ => return RunState::ActiveOrOther,
        }
    }
    if saw_cancelled {
        RunState::Cancelling
    } else if jobs.is_empty() || saw_queued {
        RunState::QueuedUnstarted
    } else {
        RunState::ActiveOrOther
    }
}

pub(super) fn github_jobs_unstarted(reply: &Value) -> bool {
    github_jobs_state(reply) == RunState::QueuedUnstarted
}

pub(super) fn gitlab_jobs_state(reply: &Value) -> RunState {
    let Some(jobs) = reply.as_array() else {
        return RunState::Unknown;
    };
    if jobs.len() >= 100 {
        return RunState::Unknown;
    }
    if jobs.iter().all(|j| {
        matches!(
            j["status"].as_str(),
            Some("created" | "pending" | "preparing")
        ) && j["started_at"].is_null()
    }) {
        RunState::QueuedUnstarted
    } else {
        RunState::ActiveOrOther
    }
}

#[cfg(test)]
pub(super) fn gitlab_jobs_unstarted(reply: &Value) -> bool {
    gitlab_jobs_state(reply) == RunState::QueuedUnstarted
}

fn observe_github(target: &Target, deadline: Instant) -> Result<Vec<Run>, String> {
    let path = format!(
        "repos/{}/actions/runs?branch={}&head_sha={}&per_page=100",
        target.project,
        encode(&target.branch),
        target.head
    );
    let reply = api(target, "GET", &path, deadline)?;
    let list = reply["workflow_runs"]
        .as_array()
        .ok_or("invalid github runs")?;
    let mut runs = Vec::new();
    for r in list {
        if !github_matches(target, r) {
            continue;
        }
        let id = r["id"].as_u64().unwrap();
        let attempt = r["run_attempt"].as_u64().filter(|n| *n > 0).unwrap_or(1);
        let Some(status) = r["status"].as_str() else {
            continue;
        };
        let Some(queued_at) =
            parse_rfc3339_ms(&r["run_started_at"]).or_else(|| parse_rfc3339_ms(&r["created_at"]))
        else {
            continue;
        };
        let state = if status == "queued" {
            let jobs_path = format!(
                "repos/{}/actions/runs/{id}/jobs?filter=latest&per_page=100",
                target.project
            );
            match api(target, "GET", &jobs_path, deadline) {
                Ok(jobs) => github_jobs_state(&jobs),
                Err(_) => RunState::Unknown,
            }
        } else if status == "completed" && r["conclusion"].as_str() == Some("cancelled") {
            RunState::Cancelled
        } else {
            RunState::ActiveOrOther
        };
        runs.push(Run {
            id,
            attempt,
            state,
            queued_at,
            url: format!(
                "https://{}/{}/actions/runs/{id}",
                target.host, target.project
            ),
        });
    }
    runs.sort_by_key(|r| r.id);
    Ok(runs)
}

fn observe_gitlab(target: &Target, deadline: Instant) -> Result<Vec<Run>, String> {
    let project = encode(&target.project);
    let path = format!(
        "projects/{project}/pipelines?ref={}&sha={}&per_page=100",
        encode(&target.branch),
        target.head
    );
    let reply = api(target, "GET", &path, deadline)?;
    let list = reply.as_array().ok_or("invalid gitlab pipelines")?;
    let mut runs = Vec::new();
    for p in list {
        let Some(id) = p["id"].as_u64().filter(|n| *n > 0) else {
            continue;
        };
        if p["ref"].as_str() != Some(target.branch.as_str())
            || p["sha"].as_str() != Some(target.head.as_str())
        {
            continue;
        }
        let Some(status) = p["status"].as_str() else {
            continue;
        };
        let Some(queued_at) = parse_rfc3339_ms(&p["created_at"]) else {
            continue;
        };
        let state = if matches!(status, "created" | "pending" | "preparing") {
            let jobs_path = format!(
                "projects/{project}/pipelines/{id}/jobs?include_retried=false&per_page=100"
            );
            match api(target, "GET", &jobs_path, deadline) {
                Ok(jobs) => gitlab_jobs_state(&jobs),
                Err(_) => RunState::Unknown,
            }
        } else {
            RunState::ActiveOrOther
        };
        runs.push(Run {
            id,
            attempt: 1,
            state,
            queued_at,
            url: format!(
                "https://{}/{}/-/pipelines/{id}",
                target.host, target.project
            ),
        });
    }
    runs.sort_by_key(|r| r.id);
    Ok(runs)
}

pub(super) fn observe(target: &Target, deadline: Instant) -> Result<Vec<Run>, String> {
    match target.provider {
        Provider::Github => observe_github(target, deadline),
        Provider::Gitlab => observe_gitlab(target, deadline),
    }
}

/// Re-verify ownership and exact state immediately before issuing a GitHub write.
/// Returns `Outcome::NotSent` only when preflight stops before any POST is sent.
pub(super) fn execute(action: &Action, deadline: Instant) -> Outcome {
    match action {
        Action::Cancel { target, run_id } => {
            if !target.can_restart() {
                return Outcome::NotSent;
            }
            let prefix = format!("repos/{}/actions/runs/{run_id}", target.project);
            let Ok(run) = api(target, "GET", &prefix, deadline) else {
                return Outcome::NotSent;
            };
            if !github_matches(target, &run)
                || run["id"].as_u64() != Some(*run_id)
                || run["run_attempt"].as_u64().unwrap_or(1) != 1
                || run["status"].as_str() != Some("queued")
            {
                return Outcome::NotSent;
            }
            let Ok(jobs) = api(
                target,
                "GET",
                &format!("{prefix}/jobs?filter=latest&per_page=100"),
                deadline,
            ) else {
                return Outcome::NotSent;
            };
            if !github_jobs_unstarted(&jobs) {
                return Outcome::NotSent;
            }
            let _ = api(target, "POST", &format!("{prefix}/cancel"), deadline);
            Outcome::SentOrUncertain
        }
        Action::Rerun { target, run_id } => {
            if !target.can_restart() {
                return Outcome::NotSent;
            }
            let prefix = format!("repos/{}/actions/runs/{run_id}", target.project);
            let Ok(run) = api(target, "GET", &prefix, deadline) else {
                return Outcome::NotSent;
            };
            if !github_matches(target, &run)
                || run["id"].as_u64() != Some(*run_id)
                || run["run_attempt"].as_u64().unwrap_or(1) != 1
                || run["status"].as_str() != Some("completed")
                || run["conclusion"].as_str() != Some("cancelled")
            {
                return Outcome::NotSent;
            }
            let _ = api(target, "POST", &format!("{prefix}/rerun"), deadline);
            Outcome::SentOrUncertain
        }
    }
}
