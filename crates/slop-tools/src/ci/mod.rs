use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["ci", "rerun"],
        flags: &[("run", 1), ("cwd", 1), ("status", 0)],
    },
    Command {
        path: &["ci", "watch"],
        flags: &[("repo", 1), ("seen", 0)],
    },
];

mod azure;
mod forge;
mod report;
pub(crate) mod session;
pub(crate) mod watch;
use regex::Regex;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command as Cmd;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "invalid CI provider response";
const FOREIGN: &str = "run does not belong to this task";
const INCOMPLETE: &str = "CI result incomplete, use --status and do not retry";
#[derive(PartialEq, Eq, Clone, Copy)]
enum Provider {
    Github,
    Gitlab,
    Azure,
}
struct Context {
    repo: PathBuf,
    branch: String,
    sha: String,
    provider: Provider,
    host: String,
    project: String,
    id: u64,
    deadline: Instant,
}
struct Job {
    id: String,
    name: String,
    result: String,
    attempt: u64,
    native: Value,
}
struct Run {
    url: String,
    result: String,
    complete: bool,
    generation: u64,
    jobs: Vec<Job>,
    stages: Vec<Value>,
    prefix: String,
    status: String,
}

fn text(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .ok_or(INVALID)
}
fn number(v: &Value) -> Result<u64> {
    v.as_u64().filter(|n| *n > 0).ok_or(INVALID)
}
fn rows(v: &Value) -> Result<&Vec<Value>> {
    v.as_array()
        .filter(|a| a.iter().all(Value::is_object))
        .ok_or(INVALID)
}
fn parse(s: &str) -> Result<Value> {
    serde_json::from_str(s).map_err(|_| INVALID)
}
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}
fn execute(repo: &Path, cmd: &mut Cmd, timeout: Duration) -> Result<String> {
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if matches!(
            name.as_ref(),
            "GIT_DIR"
                | "GIT_WORK_TREE"
                | "GIT_COMMON_DIR"
                | "GIT_INDEX_FILE"
                | "GIT_OBJECT_DIRECTORY"
                | "GIT_ALTERNATE_OBJECT_DIRECTORIES"
                | "GIT_CONFIG"
        ) {
            return Err("Git context override refused");
        }
        if name.starts_with("GIT_CONFIG_") || matches!(name.as_ref(), "GIT_ASKPASS" | "SSH_ASKPASS")
        {
            cmd.env_remove(key);
        }
    }
    cmd.current_dir(repo)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GLAB_PROMPT_DISABLED", "1")
        .env("AZURE_EXTENSION_USE_DYNAMIC_INSTALL", "no");
    let out =
        slop_core::api::process::run(cmd, timeout.min(Duration::from_secs(30)), 8 * 1024 * 1024)
            .map_err(|_| INCOMPLETE)?;
    if out.code != 0 {
        return Err("command failed, no write was retried");
    }
    Ok(String::from_utf8(out.stdout)
        .map_err(|_| INVALID)?
        .trim()
        .to_owned())
}
impl Context {
    fn call(&self, cmd: &mut Cmd) -> Result<String> {
        execute(
            &self.repo,
            cmd,
            self.deadline
                .checked_duration_since(Instant::now())
                .ok_or(INCOMPLETE)?,
        )
    }
    fn read(&self) -> Result<Run> {
        match self.provider {
            Provider::Github => self.github(),
            Provider::Gitlab => self.gitlab(),
            Provider::Azure => self.azure(),
        }
    }
    fn task(&self, branch: &str, sha: &str, default: &str) -> Result<bool> {
        if !slop_core::api::validate::is_git_sha(sha) {
            return Err(INVALID);
        }
        if branch == default {
            return Ok(false);
        }
        if branch != self.branch || sha != self.sha {
            return Err(FOREIGN);
        }
        Ok(true)
    }
    fn retryable(&self, job: &Job) -> bool {
        match (self.provider, job.result.as_str()) {
            (Provider::Github, "failure" | "timed_out") => true,
            // GitHub marks a job it dropped from the queue as cancelled without a runner.
            (Provider::Github, "cancelled") => job.native["runner_id"] == 0,
            (Provider::Github, _) => false,
            (_, result) => result == "failed",
        }
    }
    fn retry(&self, run: &Run) -> Result<()> {
        if run.generation != 1 {
            return Err("run already retried, treat the second failure as real");
        }
        let failure = if self.provider == Provider::Github {
            "failure"
        } else {
            "failed"
        };
        // A build stopped by a newer push is cancelled but can still hold failed jobs.
        if !run.complete || run.result != failure {
            return Err("run has no completed initial failed jobs");
        }
        let failed: Vec<_> = run.jobs.iter().filter(|j| self.retryable(j)).collect();
        if failed.is_empty() {
            return Err("run has no completed initial failed jobs");
        }
        match self.provider {
            Provider::Github => {
                self.api(&format!("{}/rerun-failed-jobs", run.prefix), "POST")?;
            }
            Provider::Gitlab => {
                for j in failed {
                    let v = self.api(&format!("{}/jobs/{}/retry", run.prefix, j.id), "POST")?;
                    if number(&v["pipeline"]["id"])? != self.id
                        || number(&v["id"])?.to_string() == j.id
                    {
                        return Err(INCOMPLETE);
                    }
                }
            }
            Provider::Azure => self.retry_stages(&run.stages)?,
        }
        Ok(())
    }
}

pub enum Outcome {
    Passed,
    Failed,
    /// The run has started and has no result yet.
    Queued,
}
fn passed(value: &str) -> bool {
    matches!(value, "success" | "succeeded")
}
fn outcome(value: &str) -> Outcome {
    if passed(value) {
        Outcome::Passed
    } else {
        Outcome::Failed
    }
}
pub fn run(args: &clap::ArgMatches) -> Result<Outcome> {
    let id = args
        .get_one::<String>("run")
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .ok_or("expected positive --run")?;
    let (ctx, dir) = session::open(args.get_one::<String>("cwd"), id)?;
    if args.get_flag("status") {
        let r = ctx.read()?;
        println!(
            "{}",
            json!({"run":r.url,"result":r.result,"complete":r.complete})
        );
        ctx.flakes(&r);
        return Ok(if r.complete {
            outcome(&r.result)
        } else {
            Outcome::Queued
        });
    }
    let _guard = slop_core::api::lock::Lock::acquire(&dir.join("ci-rerun.lock"))
        .map_err(|_| "another CI rerun command is active or unsafe lock")?;
    let first = ctx.read()?;
    println!("{}", json!({"run":first.url,"status_command":first.status}));
    let requested: Vec<_> = first
        .jobs
        .iter()
        .filter(|j| ctx.retryable(j))
        .map(|j| &j.name)
        .collect();
    println!("{}", json!({"requested_jobs":requested}));
    ctx.retry(&first)?;
    // The rerun has started here, so a missing answer or the end of the time is no failure.
    let mut run = None;
    let delay = Duration::from_secs(2);
    while Instant::now() + delay < ctx.deadline {
        let r = match ctx.read() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("the state after the start is unknown: {e}");
                break;
            }
        };
        if r.complete && r.generation > first.generation {
            report::changes(&first, &r);
            ctx.flakes(&r);
            return Ok(outcome(&r.result));
        }
        run = Some(r);
        std::thread::sleep(delay);
    }
    report::changes(&first, run.as_ref().unwrap_or(&first));
    println!(
        "{}",
        json!({"result":"queued","run":first.url,"next":"do not start again, read the state","status_command":first.status})
    );
    Ok(Outcome::Queued)
}
