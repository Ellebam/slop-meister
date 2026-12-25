//! Runs the same task with the old and the new text, in copies that hold nothing of the user.
use super::{Limits, case, case::Case, numbers};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::ErrorKind,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

const RUN_LIMIT: Duration = Duration::from_secs(300);
const OUTPUT: usize = 4 * 1024 * 1024;
/// The login, the network and the language. Every other value of the user stays outside.
const KEPT: [&str; 17] = [
    "HOME",
    "PATH",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NO_PROXY",
    "NODE_EXTRA_CA_CERTS",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Run {
    pub solved: bool,
    pub error: bool,
    /// New tokens, without cached reading. None when the client gave no numbers.
    pub fresh: Option<u64>,
    pub all: u64,
    pub seconds: u64,
    /// Every model that took part, by the names that the client reports.
    pub model: Option<String>,
}

pub(super) struct Trial {
    pub old: Vec<Run>,
    pub new: Vec<Run>,
    pub tokens: u64,
    /// Runs whose cost is unknown, such as one that ran out of time.
    pub unknown: usize,
    pub model: Option<String>,
    pub seconds: u64,
}

pub(super) struct Client {
    pub model: String,
    pub effort: String,
}

impl Client {
    pub fn worker() -> Result<Self, String> {
        let worker = slop_spine::api::worker("claude")?;
        Ok(Self {
            model: worker.model,
            effort: worker.effort,
        })
    }
}

/// The models of the client's last answer with their tokens, new ones and all.
pub(super) fn tokens(reply: &Value) -> Option<(String, u64, u64)> {
    let mut names = Vec::new();
    let (mut fresh, mut all) = (0, 0);
    for (name, usage) in reply["modelUsage"].as_object()? {
        let count = |key: &str| usage[key].as_u64();
        let new =
            count("inputTokens")? + count("cacheCreationInputTokens")? + count("outputTokens")?;
        let sum = new + count("cacheReadInputTokens")?;
        fresh += new;
        all += sum;
        if sum > 0 {
            names.push(name.as_str());
        }
    }
    names.sort_unstable();
    let names = names.join(", ");
    // The record keeps the names, so an answer with unusable ones counts as one without numbers.
    let usable = (1..=200).contains(&names.len()) && !names.contains(char::is_control);
    usable.then_some((names, fresh, all))
}

/// A folder below /tmp, because the client tells the agent about the Git project around its folder.
pub(super) fn folder() -> Result<tempfile::TempDir, String> {
    let bad = |e: std::io::Error| format!("cannot create the copy: {e}");
    let copy = tempfile::Builder::new()
        .prefix("trial-")
        .tempdir_in(Path::new("/tmp").canonicalize().map_err(bad)?)
        .map_err(bad)?;
    if copy.path().ancestors().any(|p| p.join(".git").exists()) {
        return Err("/tmp is inside a Git project, so a trial would see it".into());
    }
    Ok(copy)
}

/// The client with nothing of the user but the login, the network and the language.
pub(super) fn client(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for name in KEPT {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd
}

fn once(
    case: &Case,
    dir: &Path,
    client: &Client,
    new: bool,
    left: Duration,
) -> Result<Run, String> {
    let copy = folder()?;
    let work = copy.path().join("project");
    case.copy(dir, &work, new)?;
    let mut cmd = self::client(Path::new("claude"));
    cmd.current_dir(&work)
        .args(["-p", "--safe-mode", "--restricted", "--strict-mcp-config"])
        .args(["--setting-sources", "", "--disable-slash-commands"])
        .args(["--tools", "Read,Grep,Glob,Edit,Write"])
        .args([
            "--permission-mode",
            "acceptEdits",
            "--no-session-persistence",
        ])
        .args(["--model", &client.model, "--effort", &client.effort])
        .args(["--output-format", "json"]);
    // Safe mode loads no rules at all, so the start text of the project is given by hand.
    let start = work.join(case::START);
    if start.exists() {
        cmd.arg("--append-system-prompt").arg(case::text(&start)?);
    }
    let begun = Instant::now();
    let output =
        match crate::remote::input(&mut cmd, case.task.as_bytes(), left.min(RUN_LIMIT), OUTPUT) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err("claude is not installed".into());
            }
            output => output.ok(),
        };
    // A run that hangs or floods its output has failed, it does not end the round.
    let reply: Value = output
        .as_ref()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or_default();
    let (model, fresh, all) = match tokens(&reply) {
        Some((model, fresh, all)) => (Some(model), Some(fresh), all),
        None => (None, None, 0),
    };
    let error = output.is_none_or(|o| o.code != 0) || reply["is_error"] != false;
    Ok(Run {
        solved: !error && case::solved(&case.expect, &work),
        error,
        fresh,
        all,
        seconds: begun.elapsed().as_secs(),
        model,
    })
}

pub(super) fn run(
    case: &Case,
    dir: &Path,
    client: &Client,
    limits: &Limits,
) -> Result<Trial, String> {
    let begun = Instant::now();
    let time = Duration::from_secs(limits.max_minutes.saturating_mul(60));
    let mut trial = Trial {
        old: vec![],
        new: vec![],
        tokens: 0,
        unknown: 0,
        model: None,
        seconds: 0,
    };
    let mut largest = 0;
    for _ in 0..numbers::RUNS {
        let left = time.saturating_sub(begun.elapsed());
        if left.is_zero() || trial.tokens + largest > limits.max_tokens {
            break;
        }
        // Both sides run at the same moment, so the service treats them alike.
        let (old, new) = std::thread::scope(|s| {
            let old = s.spawn(|| once(case, dir, client, false, left));
            let new = once(case, dir, client, true, left);
            (old.join(), new)
        });
        let (mut old, mut new) = (old.map_err(|_| "a run broke off")??, new?);
        let pair = old.all + new.all;
        for run in [&mut old, &mut new] {
            trial.unknown += usize::from(run.fresh.is_none());
            // The settings may hold a short name, so the first run says which models take part. Any other set, such as after a switch, would make the two sides unequal, so its numbers do not count.
            trial.model = trial.model.take().or_else(|| run.model.clone());
            if run.model != trial.model {
                run.fresh = None;
            }
        }
        // A run without numbers has an unknown cost, so nothing more is spent after it.
        let blind = old.fresh.is_none() || new.fresh.is_none();
        largest = largest.max(pair);
        trial.tokens += pair;
        trial.old.push(old);
        trial.new.push(new);
        if blind || numbers::too_easy(case.number, &trial.old) {
            break;
        }
    }
    trial.seconds = begun.elapsed().as_secs();
    Ok(trial)
}
