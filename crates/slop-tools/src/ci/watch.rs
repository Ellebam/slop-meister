//! A watch of a GitHub repository without the Orca app. Orca runs it as the precheck of a bot
//! automation, so exit 0 wakes the bot. It only reads.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Orca shows a failed check like a quiet one, so an hour of failures wakes the bot.
const FAILURES: u32 = 12;
/// A wake can get lost, so it comes again while the bot has not read the news.
const REPEAT: u64 = 30 * 60;
/// Orca stops a precheck after 60 seconds, and a stopped check cannot count its failure.
const LIMIT: Duration = Duration::from_secs(50);
/// `gh` lists at most this many comments and reviews of a thread.
const PAGE: usize = 100;

type Threads = BTreeMap<String, BTreeSet<String>>;

#[derive(Default, Serialize, Deserialize)]
struct State {
    /// Empty before the first check. Threads that `gh` no longer lists stay, so they are not new later.
    known: Option<Threads>,
    news: Vec<String>,
    failures: u32,
    error: String,
    told: Option<(u64, usize, bool)>,
}

/// Text from outside must not start a line of its own or fill the state file.
fn clean(text: &str) -> String {
    text.replace(char::is_control, " ")
        .chars()
        .take(1000)
        .collect()
}

fn gh(args: &[&str], start: Instant) -> Result<String, String> {
    let mut cmd = Command::new("gh");
    cmd.args(args).env("GH_PROMPT_DISABLED", "1");
    let out = slop_core::api::process::run(
        &mut cmd,
        LIMIT.saturating_sub(start.elapsed()),
        64 * 1024 * 1024,
    )
    .map_err(|e| format!("gh: {e}"))?;
    match out.code {
        0 => String::from_utf8(out.stdout).map_err(|_| "gh: unreadable answer".into()),
        124 => Err("gh: no answer in time".into()),
        code => {
            let error = String::from_utf8_lossy(&out.stderr);
            Err(format!("{} (gh ended with {code})", clean(error.trim())))
        }
    }
}

fn list(kind: &str, repo: &str, fields: &str, start: Instant) -> Result<Vec<Value>, String> {
    let search = "involves:@me sort:updated-desc";
    let args = [
        kind, "list", "-R", repo, "--state", "all", "--search", search, "--json", fields,
    ];
    match gh(&args, start) {
        Err(e) if e.contains("disabled issues") => Ok(vec![]),
        out => serde_json::from_str(&out?).map_err(|_| "gh: unreadable answer".into()),
    }
}

fn lines(kind: &str, thread: &Value, me: &str) -> (String, BTreeSet<String>) {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let rows = |key: &str| thread[key].as_array().cloned().unwrap_or_default();
    let mut all = vec![text(&thread["state"])];
    let (comments, reviews) = (rows("comments"), rows("reviews"));
    if comments.len().max(reviews.len()) >= PAGE {
        all.push(format!(
            "has {PAGE} entries or more, last change {}",
            text(&thread["updatedAt"])
        ));
    }
    for c in comments.iter().filter(|c| c["viewerDidAuthor"] != true) {
        let (who, url) = (text(&c["author"]["login"]), text(&c["url"]));
        all.push(format!("comment by {who} {url}"));
    }
    for r in reviews.iter().filter(|r| r["author"]["login"] != me) {
        let (who, at) = (text(&r["author"]["login"]), text(&r["submittedAt"]));
        all.push(format!("review {} by {who} {at}", text(&r["state"])));
    }
    let mut failed = BTreeSet::new();
    let (mut pending, checks) = (false, rows("statusCheckRollup"));
    for c in &checks {
        // An action has a name, a conclusion and an end. A status has a context, a state and a start.
        let either = |a: &str, b: &str| text(if c[a].is_null() { &c[b] } else { &c[a] });
        match either("conclusion", "state").as_str() {
            "" | "PENDING" | "EXPECTED" => pending = true,
            "SUCCESS" | "SKIPPED" | "NEUTRAL" => {}
            // The time tells a second failure on the same commit from the first.
            _ => {
                let (name, at) = (
                    either("name", "context"),
                    either("completedAt", "startedAt"),
                );
                failed.insert(format!("{name} {at}"));
            }
        }
    }
    let commit: String = text(&thread["headRefOid"]).chars().take(7).collect();
    if !failed.is_empty() {
        let names: Vec<_> = failed.into_iter().collect();
        all.push(format!("{commit} checks not passed: {}", names.join(", ")));
    } else if !pending && !checks.is_empty() {
        all.push(format!("{commit} all listed checks passed"));
    }
    let id = format!("{kind} {}", thread["number"]);
    let line = |l: String| clean(&format!("{id} {l}"));
    let set = all.into_iter().map(line).collect();
    (id, set)
}

fn read(repo: &str) -> Result<Threads, String> {
    let start = Instant::now();
    let me = gh(&["api", "--method", "GET", "user", "--jq", ".login"], start)?;
    let fields = "number,state,updatedAt,comments";
    let pr = format!("{fields},headRefOid,reviews,statusCheckRollup");
    let mut all = Threads::new();
    for (kind, command, fields) in [("PR", "pr", pr.as_str()), ("issue", "issue", fields)] {
        let found = list(command, repo, fields, start)?;
        all.extend(found.iter().map(|t| lines(kind, t, me.trim())));
    }
    Ok(all)
}

impl State {
    /// A state that cannot be read or saved would keep the watch quiet for ever.
    fn restart(cause: &io::Error) -> Self {
        let line = clean(&format!(
            "The memory of this watch was unusable and starts again, so read your open threads fresh: {cause}"
        ));
        Self {
            news: vec![line],
            ..Self::default()
        }
    }
    fn add(&mut self, result: Result<Threads, String>) {
        match result {
            Err(e) => {
                self.failures += 1;
                self.error = e;
            }
            Ok(threads) => {
                self.failures = 0;
                let Some(known) = &mut self.known else {
                    self.known = Some(threads);
                    return;
                };
                for (id, lines) in threads {
                    let old = known.entry(id).or_default();
                    self.news.extend(lines.difference(old).cloned());
                    *old = lines;
                }
            }
        }
    }
    fn broken(&self) -> bool {
        self.failures >= FAILURES
    }
    fn wake(&mut self, now: u64) -> bool {
        let tell = (self.news.len(), self.broken());
        if tell == (0, false) {
            self.told = None;
            return false;
        }
        if self
            .told
            .is_some_and(|(at, news, broken)| (news, broken) == tell && now.abs_diff(at) < REPEAT)
        {
            return false;
        }
        self.told = Some((now, tell.0, tell.1));
        true
    }
}

fn load(path: &std::path::Path) -> io::Result<State> {
    match slop_core::api::state::load(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(State::default()),
        state => state,
    }
}

/// Returns whether to wake the bot. With `seen` it prints the news for the bot and forgets them.
pub fn run(args: &clap::ArgMatches) -> io::Result<bool> {
    let part = |s: &str| {
        !matches!(s, "" | "." | "..")
            && !s.starts_with('-')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    let repo = args
        .get_one::<String>("repo")
        .filter(|r| r.split_once('/').is_some_and(|(a, b)| part(a) && part(b)))
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "expected --repo OWNER/NAME"))?;
    let path = PathBuf::from("watches").join(format!("{}.json", repo.replace('/', "_")));
    if args.get_flag("seen") {
        let mut state = load(&path)?;
        state.news.iter().for_each(|line| println!("{line}"));
        if state.broken() {
            println!("{} checks in a row failed: {}", state.failures, state.error);
            state.failures = 0;
        }
        state.news.clear();
        state.told = None;
        slop_core::api::state::save(&path, &state)?;
        return Ok(true);
    }
    std::fs::create_dir_all("watches")?;
    let result = read(repo);
    if let Err(e) = &result {
        eprintln!("{e}");
    }
    // Load after the slow read, because the bot can run `--seen` meanwhile.
    let mut state = match load(&path) {
        Ok(state) => state,
        Err(e) => {
            std::fs::remove_file(&path)?;
            State::restart(&e)
        }
    };
    let told = state.told;
    state.add(result);
    // The run history of Orca keeps this output.
    state.news.iter().for_each(|line| println!("{line}"));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let mut wake = state.wake(now.as_secs());
    match slop_core::api::state::save(&path, &state) {
        Err(e) if e.kind() == ErrorKind::FileTooLarge => {
            state = State::restart(&e);
            state.told = told;
            wake = state.wake(now.as_secs());
            slop_core::api::state::save(&path, &state)?;
        }
        saved => saved?,
    }
    Ok(wake)
}
