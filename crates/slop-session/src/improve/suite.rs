//! Repeats real failures of agents with the full client, its shell, and texts that a person can edit.
use super::{
    Limits,
    case::{self, Expect},
    trial::{self, Client},
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    ffi::OsString,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// So many clients run at the same moment.
const WIDTH: usize = 8;
const RUNS: usize = 4;
const MOST_RUNS: usize = 20;
const RUN_LIMIT: Duration = Duration::from_secs(300);
const TRACE: usize = 16 * 1024 * 1024;
const SEEN_CHARS: usize = 160;
/// The shell and the files of a session. Nothing here reaches another session, a server or a person.
const TOOLS: &str = "Bash,Read,Edit,Write,Agent,Skill";
/// Settings that start a program outside of the sandbox.
const PROGRAMS: [&str; 8] = [
    "hooks",
    "apiKeyHelper",
    "awsAuthRefresh",
    "awsCredentialExport",
    "gcpAuthRefresh",
    "otelHeadersHelper",
    "statusLine",
    "fileSuggestion",
];
const SYSTEM_PATH: &str = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// What the real sessions ran into, as a rule that needs no opinion.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Failure {
    /// Only calls whose input matches count.
    call: Option<String>,
    /// The text of one tool result matches.
    result: Option<String>,
    /// One tool result is larger.
    result_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    problem: String,
    task: String,
    expect: Vec<Expect>,
    failure: Failure,
}

enum Check {
    Match(Regex),
    Larger(usize),
}

struct Case {
    name: String,
    dir: PathBuf,
    file: File,
    call: Regex,
    check: Check,
}

#[derive(Default)]
struct Try {
    done: bool,
    error: bool,
    /// The models that took part, as the client reports them.
    model: String,
    seen: Option<String>,
    calls: usize,
    fresh: u64,
    all: u64,
    seconds: u64,
}

impl Case {
    fn open(dir: &Path) -> Result<Self, String> {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let bad = |e: String| format!("{name}/case.json: {e}");
        let file: File = serde_json::from_str(&case::text(&dir.join("case.json"))?)
            .map_err(|e| bad(e.to_string()))?;
        if file.problem.trim().is_empty() || file.task.trim().is_empty() {
            return Err(bad("problem or task is empty".into()));
        }
        case::usable(&file.expect).map_err(bad)?;
        let rule = |text: &str| Regex::new(text).map_err(|e| bad(e.to_string()));
        let check = match (&file.failure.result, file.failure.result_bytes) {
            (Some(text), None) if !text.is_empty() => Check::Match(rule(text)?),
            (None, Some(most)) if most > 0 => Check::Larger(most),
            _ => {
                return Err(bad(
                    "failure needs either result, a rule for the text, or result_bytes above 0"
                        .into(),
                ));
            }
        };
        let call = rule(file.failure.call.as_deref().unwrap_or_default())?;
        Ok(Self {
            name: name.into(),
            dir: dir.into(),
            file,
            call,
            check,
        })
    }

    /// The first place that shows the failure.
    fn seen(&self, results: &[(String, String)]) -> Option<String> {
        let ours = results.iter().filter(|(call, _)| self.call.is_match(call));
        ours.map(|(_, text)| text)
            .find_map(|text| match &self.check {
                Check::Match(rule) => rule.find(text).map(|m| {
                    let line = text[m.start()..].lines().next().unwrap_or_default();
                    line.chars().take(SEEN_CHARS).collect()
                }),
                Check::Larger(most) => {
                    (text.len() > *most).then(|| format!("{} bytes in one result", text.len()))
                }
            })
    }
}

fn cases(dir: &Path, names: &[&String]) -> Result<Vec<Case>, String> {
    let bad = |e: std::io::Error| format!("cannot read {}: {e}", dir.display());
    let mut dirs: Vec<PathBuf> = vec![];
    for entry in fs::read_dir(dir).map_err(bad)? {
        let entry = entry.map_err(bad)?;
        if entry.path().join("case.json").exists() {
            dirs.push(entry.path());
        }
    }
    dirs.sort();
    for name in names {
        if !dirs.iter().any(|d| d.ends_with(name)) {
            return Err(format!("no case {name} in {}", dir.display()));
        }
    }
    dirs.retain(|d| names.is_empty() || names.iter().any(|n| d.ends_with(n)));
    if dirs.is_empty() {
        return Err(format!("no case in {}", dir.display()));
    }
    dirs.iter().map(|d| Case::open(d)).collect()
}

/// The settings under test, inside a fence that they cannot open.
fn settings(setup: &Path, root: &Path, home: &Path) -> Result<Value, String> {
    let mut settings: Value = serde_json::from_str(&case::text(&setup.join("settings.json"))?)
        .map_err(|e| format!("settings.json: {e}"))?;
    let all = settings.as_object_mut().ok_or("settings.json: no object")?;
    if let Some(key) = PROGRAMS.iter().find(|key| all.contains_key(**key)) {
        return Err(format!(
            "settings.json: a program from {key} runs outside the fence with your real login, so take {key} out"
        ));
    }
    let mut own = vec![home.to_owned()];
    // The folder with the login can lie outside of the home folder.
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        let dir = fs::canonicalize(dir).map_err(|e| format!("CLAUDE_CONFIG_DIR: {e}"))?;
        if !dir.starts_with(home) {
            own.push(dir);
        }
    }
    let inside = root.display();
    let mut deny = vec![format!("Edit(/{inside}/project/.claude/**)")];
    for dir in &own {
        let dir = dir.display();
        deny.extend([format!("Read(/{dir}/**)"), format!("Edit(/{dir}/**)")]);
    }
    // The sandbox holds only the shell, so the file tools get their own list. The client refuses the rest.
    let mut allow = vec![
        "Bash".to_owned(),
        "Agent".into(),
        "Skill".into(),
        format!("Read(/{inside}/**)"),
    ];
    allow.extend(["project", "tmp"].map(|dir| format!("Edit(/{inside}/{dir}/**)")));
    all.insert("permissions".into(), json!({"allow": allow, "deny": deny}));
    // A project can bring hooks too, and they would run outside of the sandbox.
    all.insert("disableAllHooks".into(), json!(true));
    // Other sessions keep their scratch in /tmp, and a backup of the home can lie on another disk.
    let others = ["/tmp", "/Volumes", "/media", "/mnt"].map(fs::canonicalize);
    own.extend(others.into_iter().flatten());
    all.insert(
        "sandbox".into(),
        json!({
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": true,
            // The client itself starts Git outside of the sandbox, so the agent cannot write to its PATH and home.
            "filesystem": {
                "allowWrite": [root.join("project"), root.join("tmp")],
                "denyWrite": [root.join("project/.claude")],
                "denyRead": own,
                "allowRead": [root],
            },
            "network": {"allowedDomains": [], "deniedDomains": ["*"]},
        }),
    );
    Ok(settings)
}

/// Gives the made-up home the login of the client. The fence keeps the agent itself out of it.
fn login(real: &Path, made_up: &Path) -> std::io::Result<()> {
    let mut links = vec!["Library/Keychains"];
    if std::env::var_os("CLAUDE_CONFIG_DIR").is_none() {
        links.extend([".claude", ".claude.json"]);
    }
    for link in links {
        let from = real.join(link);
        if from.exists() {
            let to = made_up.join(link);
            fs::create_dir_all(to.parent().unwrap_or(made_up))?;
            std::os::unix::fs::symlink(from, to)?;
        }
    }
    Ok(())
}

fn program(name: &str) -> Result<PathBuf, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{name} is not installed"))
}

/// Puts the case and the setup into the throwaway folder, as a session would find them.
fn prepare(case: &Case, setup: &Path, root: &Path, home: &Path) -> Result<OsString, String> {
    let bad = |e: std::io::Error| format!("cannot create the copy: {e}");
    let work = root.join("project");
    for dir in ["project", "home", "bin", "shell", "tmp"] {
        fs::create_dir(root.join(dir)).map_err(bad)?;
    }
    case::copy(&case.dir.join("project"), &work)?;
    if case.dir.join("home").exists() {
        case::copy(&case.dir.join("home"), &root.join("home"))?;
    }
    case::copy(&setup.join("shell"), &root.join("shell"))?;
    case::copy(&setup.join("skills"), &work.join(".claude/skills"))?;
    for entry in fs::read_dir(setup.join("bin")).map_err(bad)? {
        let entry = entry.map_err(bad)?;
        fs::copy(entry.path(), root.join("bin").join(entry.file_name())).map_err(bad)?;
    }
    fs::write(
        work.join("CLAUDE.md"),
        case::text(&setup.join("CLAUDE.md"))?,
    )
    .map_err(bad)?;
    let settings = settings(setup, root, home)?.to_string();
    fs::write(root.join("settings.json"), settings).map_err(bad)?;
    let start = work.join(case::START);
    let own = if start.exists() {
        case::text(&start)?
    } else {
        String::new()
    };
    let system = format!("{}\n\n{own}", case::text(&setup.join("system.md"))?);
    fs::write(root.join("system.md"), system).map_err(bad)?;

    let mut path = root.join("bin").into_os_string();
    path.push(":");
    path.push(SYSTEM_PATH);
    let run = |program: &str, args: &[&str]| -> Result<(), String> {
        let status = Command::new(program)
            .args(args)
            .current_dir(&work)
            .env_clear()
            .env("PATH", &path)
            .env("HOME", root.join("home"))
            .env("TMPDIR", root.join("tmp"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()
            .map_err(bad)?;
        if !status.success() {
            return Err(format!("{}: {program} {args:?} failed", case.name));
        }
        Ok(())
    };
    run("git", &["init", "--quiet"])?;
    run("git", &["config", "user.name", "Robin"])?;
    run("git", &["config", "user.email", "robin@example.invalid"])?;
    // A real session gets these from its launch, so the project does not know them.
    fs::write(work.join(".git/info/exclude"), "/CLAUDE.md\n/.claude/\n").map_err(bad)?;
    run("git", &["add", "--all"])?;
    run("git", &["commit", "--quiet", "--message", "Start"])?;
    let script = case.dir.join("start.sh");
    if script.exists() {
        let script = script.canonicalize().map_err(bad)?;
        run("sh", &[script.to_str().ok_or("unusable path")?])?;
    }
    for file in ["settings.json", "settings.local.json"] {
        if fs::symlink_metadata(work.join(".claude").join(file)).is_ok() {
            return Err(format!(
                "{}: a project cannot bring its own .claude/{file}, because it could open the fence",
                case.name
            ));
        }
    }
    login(home, &root.join("home")).map_err(bad)?;
    Ok(path)
}

struct Record {
    calls: usize,
    /// The input of each call with the text of its result.
    results: Vec<(String, String)>,
    /// The closing event of the client.
    last: Value,
}

fn read(trace: &[u8]) -> Record {
    let mut calls = HashMap::new();
    let (mut results, mut last) = (vec![], Value::Null);
    for line in trace.split(|b| *b == b'\n') {
        let Ok(event) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        for part in event["message"]["content"].as_array().into_iter().flatten() {
            let id = |key: &str| part[key].as_str().unwrap_or_default().to_owned();
            if part["type"] == "tool_use" {
                calls.insert(id("id"), part["input"].to_string());
            } else if part["type"] == "tool_result" {
                let text = match &part["content"] {
                    Value::Array(parts) => {
                        parts.iter().filter_map(|p| p["text"].as_str()).collect()
                    }
                    text => text.as_str().unwrap_or_default().to_owned(),
                };
                let call = calls.get(&id("tool_use_id")).cloned().unwrap_or_default();
                results.push((call, text));
            }
        }
        if event["type"] == "result" {
            last = event;
        }
    }
    Record {
        calls: calls.len(),
        results,
        last,
    }
}

fn once(
    case: &Case,
    setup: &Path,
    client: &Client,
    keep: Option<&Path>,
    number: usize,
) -> Result<Try, String> {
    let home = super::home()?;
    let home = home.canonicalize().map_err(|e| e.to_string())?;
    let copy = trial::folder()?;
    let root = copy.path();
    let path = prepare(case, setup, root, &home)?;
    let work = root.join("project");
    let mut cmd = trial::client(&program("claude")?);
    cmd.current_dir(&work)
        .env("PATH", path)
        .env("HOME", root.join("home"))
        .env("ZDOTDIR", root.join("shell"))
        .env("TMPDIR", root.join("tmp"))
        .env("CLAUDE_CODE_TMPDIR", root.join("tmp"))
        .args(["-p", "--setting-sources", "project", "--strict-mcp-config"])
        .args(["--tools", TOOLS, "--no-session-persistence"])
        .args(["--permission-mode", "dontAsk"])
        .args(["--model", &client.model, "--effort", &client.effort])
        .args(["--output-format", "stream-json", "--verbose"])
        .arg("--settings")
        .arg(root.join("settings.json"))
        .arg("--append-system-prompt-file")
        .arg(root.join("system.md"));
    // The agent has a shell here and could print them, so only the stored login works.
    for name in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
    ] {
        cmd.env_remove(name);
    }
    if let Some(shell) = std::env::var_os("SHELL") {
        cmd.env("SHELL", shell);
    }
    let begun = Instant::now();
    let output = match crate::remote::input(&mut cmd, case.file.task.as_bytes(), RUN_LIMIT, TRACE) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Err("claude is not installed".into()),
        output => output.ok(),
    };
    let trace = output.as_ref().map_or(&[][..], |o| &o.stdout);
    if let Some(dir) = keep {
        fs::write(dir.join(format!("{}.{number}.jsonl", case.name)), trace)
            .map_err(|e| format!("cannot write the record: {e}"))?;
    }
    let record = read(trace);
    let tokens = trial::tokens(&record.last);
    let known = tokens.is_some();
    let (model, fresh, all) = tokens.unwrap_or_default();
    let error = output.as_ref().is_none_or(|o| o.code != 0) || record.last["is_error"] != false;
    Ok(Try {
        done: !error && case::solved(&case.file.expect, &work),
        // Without numbers the cost is unknown, so such a run counts as broken too.
        error: error || !known,
        model,
        seen: case.seen(&record.results),
        calls: record.calls,
        fresh,
        all,
        seconds: begun.elapsed().as_secs(),
    })
}

fn row(case: &Case, tries: &[Try]) -> Value {
    let mean = |of: fn(&Try) -> u64| {
        tries.iter().map(of).sum::<u64>() / u64::try_from(tries.len().max(1)).unwrap_or(1)
    };
    json!({
        "case": case.name,
        "problem": case.file.problem,
        "runs": tries.len(),
        "done": tries.iter().filter(|t| t.done).count(),
        "failed_as_before": tries.iter().filter(|t| t.seen.is_some()).count(),
        "clean": tries.iter().filter(|t| t.clean()).count(),
        "errors": tries.iter().filter(|t| t.error).count(),
        "calls": mean(|t| t.calls as u64),
        "new_tokens": mean(|t| t.fresh),
        "all_tokens": mean(|t| t.all),
        "seconds": mean(|t| t.seconds),
        "seen": tries.iter().filter_map(|t| t.seen.as_deref()).collect::<Vec<_>>(),
    })
}

impl Try {
    /// The task is done and the old failure stayed away.
    fn clean(&self) -> bool {
        self.done && self.seen.is_none()
    }
}

pub(super) fn run(
    dir: &Path,
    setup: &Path,
    names: &[&String],
    runs: Option<&str>,
    keep: Option<&Path>,
    limits: &Limits,
) -> Result<Value, String> {
    let runs = match runs.map(str::parse) {
        None => RUNS,
        Some(Ok(n)) if (1..=MOST_RUNS).contains(&n) => n,
        _ => return Err(format!("--runs takes 1 to {MOST_RUNS}")),
    };
    let cases = cases(dir, names)?;
    if let Some(dir) = keep {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    for name in ["HTTPS_PROXY", "HTTP_PROXY", "ANTHROPIC_BASE_URL"] {
        if std::env::var_os(name).is_some_and(|v| v.to_string_lossy().contains('@')) {
            return Err(format!(
                "{name} holds a password, which the shell of the agent could print"
            ));
        }
    }
    let client = Client::worker()?;
    let begun = Instant::now();
    let most = limits.max_tokens.saturating_mul(cases.len() as u64);
    let time = Duration::from_secs(limits.max_minutes.saturating_mul(60));
    let next = AtomicUsize::new(0);
    let found: Mutex<(Vec<Vec<Try>>, u64)> =
        Mutex::new((cases.iter().map(|_| vec![]).collect(), 0));
    let total = cases.len() * runs;
    // Every case gets its first run before one gets its second, so a limit cuts all alike.
    let work = || -> Result<(), String> {
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let spent = found.lock().map_err(|_| "a run broke off")?.1;
            if at >= total || spent >= most || begun.elapsed() >= time {
                return Ok(());
            }
            let which = at % cases.len();
            let one = once(&cases[which], setup, &client, keep, at / cases.len())
                .inspect_err(|_| next.store(total, Ordering::Relaxed))?;
            let mut found = found.lock().map_err(|_| "a run broke off")?;
            found.1 += one.all;
            found.0[which].push(one);
        }
    };
    std::thread::scope(|s| {
        let all: Vec<_> = (0..WIDTH.min(total)).map(|_| s.spawn(work)).collect();
        all.into_iter()
            .try_for_each(|t| t.join().map_err(|_| "a run broke off")?)
    })?;
    let (tries, tokens) = found.into_inner().map_err(|_| "a run broke off")?;
    let flat: Vec<&Try> = tries.iter().flatten().collect();
    let clean = flat.iter().filter(|t| t.clean()).count();
    Ok(json!({
        "cases": cases.iter().zip(&tries).map(|(c, t)| row(c, t)).collect::<Vec<_>>(),
        "score": {"clean": clean, "runs": flat.len(), "percent": clean * 100 / flat.len().max(1)},
        "complete": flat.len() == total,
        // More than one entry means that the runs do not compare.
        "models": flat.iter().filter(|t| !t.model.is_empty()).map(|t| &t.model).collect::<BTreeSet<_>>(),
        "effort": client.effort,
        "cost": {
            "tokens": tokens,
            "new_tokens": flat.iter().map(|t| t.fresh).sum::<u64>(),
            "seconds": begun.elapsed().as_secs(),
        },
    }))
}
