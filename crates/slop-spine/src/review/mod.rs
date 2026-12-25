use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["review", "run"],
    flags: &[
        ("direction", 1),
        ("candidate", 1),
        ("read-dir", 1),
        ("mode", 1),
        ("cwd", 1),
        ("prompt", 1),
        ("prompt-file", 1),
        ("guide", 1),
        ("effort", 1),
        ("model", 1),
        ("allowed-by", 1),
    ],
}];
mod evidence;
pub(crate) mod members;
pub(crate) mod models;
pub(crate) mod runner;
use crate::{Result, arg, candidate, digest, lock::Session, read_text, stage::Stage};
use members::Group;
use regex::Regex;
pub use runner::redact;
use rustix::process::Pid;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Replaces the open review questions of a stage, or of every stage, on the decision board.
pub(crate) type Ask =
    fn(&Path, Option<&str>, Option<serde_json::Value>) -> Result<serde_json::Value>;

const FREE_TEST: &str = "First do a free test. Until it is done, do not open the guide, the diff or the source. From the goal and the access below, use the running product as its user would and try to break it. Choose your own inputs and order of steps. Report everything that is wrong, confusing or annoying as a finding with the exact input and what you saw. Report the free test as scenario free_test, as could_not_run when you did not use the running product.";
const GUIDE: &str = "support-guide.md";
const REPAIR: &str = "repair.diff";
/// How many plan checks, support reviews and end reviews a pull request gets, each.
const LIMIT: usize = 2;
const NEXT: &str = "This review is used up for the task. No reviewer started, and this is no approval. If lost data, a leaked secret or an opened permission is still open, do not ship, mail your manager. Otherwise repair once, run the affected tests, list what stays open as known limits and go on to deliver. Only the operator can allow one more review, then add --allowed-by with the words of the operator.";
const EXEMPT: &str = "The plan says that this change has no observable behavior. If the diff does change something a user sees or an AI reply, report that as a finding.";

const RUN: &str = "review-run.json";

// What a killed review leaves behind. The reviewer is its process number and start time.
#[derive(Deserialize, Serialize)]
struct Running {
    dir: PathBuf,
    reviewer: Option<(i32, String)>,
}
impl Running {
    fn clear(&self) -> Result<()> {
        if let Some((pid, start)) = &self.reviewer
            && let Some(group) = Pid::from_raw(*pid)
            && started(group).as_ref() == Some(start)
        {
            runner::stop(group, || ());
        }
        let left = |why: &str| format!("left {}: {why}", self.dir.display());
        match self.dir.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Ok(meta)
                if meta.is_dir()
                    && meta.uid() == rustix::process::getuid().as_raw()
                    && self.dir.file_name().is_some()
                    && self.dir.parent() == Some(&std::env::temp_dir()) =>
            {
                crate::receipt::remove_tree(&self.dir).map_err(|e| left(&e))
            }
            _ => Err(left("not a review folder of this workspace")),
        }
    }
}

// The start time tells a process from a later one with the same number.
fn started(pid: Pid) -> Option<String> {
    let mut cmd = std::process::Command::new("/bin/ps");
    cmd.env("LC_ALL", "C").env("TZ", "UTC0");
    cmd.args(["-p", &pid.to_string(), "-o", "stat=,lstart="]);
    let limit = std::time::Duration::from_secs(10);
    let out = slop_core::api::process::run(&mut cmd, limit, 1024).ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let (state, start) = text.trim().split_once(' ')?;
    (out.code == 0 && !state.starts_with('Z')).then(|| start.trim().to_owned())
}

// The one folder of a review. It goes on every way out, and the record goes with it.
pub(crate) struct Scratch<'a> {
    s: &'a Session,
    dir: PathBuf,
}
impl<'a> Scratch<'a> {
    // The session lock is held, so the review of an older record has ended.
    fn open(s: &'a Session) -> Result<Self> {
        if s.dir.join(RUN).symlink_metadata().is_ok()
            && let Err(e) = s.load::<Running>(RUN)?.clear()
        {
            eprintln!("{e}");
        }
        let dir = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()
            .map_err(|e| e.to_string())?
            .keep();
        let scratch = Self { s, dir };
        scratch.save(None)?;
        Ok(scratch)
    }
    fn save(&self, reviewer: Option<(i32, String)>) -> Result<()> {
        let dir = self.dir.clone();
        self.s.save(RUN, &Running { dir, reviewer })
    }
    // Without a start time the reviewer has ended already, or no later review could end it.
    fn reviewer(&self, pid: Pid) -> Result<bool> {
        let start = started(pid);
        let found = start.is_some();
        self.save(start.map(|start| (pid.as_raw_nonzero().get(), start)))?;
        Ok(found)
    }
    fn copy(&self, name: &str) -> Result<PathBuf> {
        let dir = self.dir.join(name);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| e.to_string())?;
        Ok(dir)
    }
}
impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        match crate::receipt::remove_tree(&self.dir) {
            Err(e) => eprintln!("left {}: {e}", self.dir.display()),
            Ok(()) => {
                let _ = std::fs::remove_file(self.s.dir.join(RUN));
            }
        }
    }
}

fn directory_digest(root: &Path) -> Result<String> {
    fn push_bytes(buf: &mut Vec<u8>, bytes: &[u8]) {
        buf.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        buf.extend_from_slice(bytes);
    }
    fn walk(base: &Path, dir: &Path, buf: &mut Vec<u8>) -> Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name();
            if dir == base && (name == ".slopmeister-config" || name == ".slopmeister-tmp") {
                continue;
            }
            let path = entry.path();
            let rel = path.strip_prefix(base).unwrap_or(&path);
            let meta = path
                .symlink_metadata()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let mode = meta.mode() & 0o7777;
            if meta.is_symlink() {
                let target =
                    std::fs::read_link(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                buf.push(b'L');
                push_bytes(buf, rel.as_os_str().as_encoded_bytes());
                push_bytes(buf, target.as_os_str().as_encoded_bytes());
            } else if meta.is_dir() {
                buf.push(b'D');
                buf.extend_from_slice(&mode.to_be_bytes());
                push_bytes(buf, rel.as_os_str().as_encoded_bytes());
                walk(base, &path, buf)?;
            } else if meta.is_file() {
                let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                buf.push(b'F');
                buf.extend_from_slice(&mode.to_be_bytes());
                push_bytes(buf, rel.as_os_str().as_encoded_bytes());
                push_bytes(buf, digest(bytes).as_bytes());
            } else {
                buf.push(b'O');
                buf.extend_from_slice(&mode.to_be_bytes());
                push_bytes(buf, rel.as_os_str().as_encoded_bytes());
            }
        }
        Ok(())
    }
    let mut buf = Vec::new();
    walk(root, root, &mut buf)?;
    Ok(digest(buf))
}
fn plan_section(text: &str) -> Result<Option<String>> {
    const HEADING: &str = "## Plan";
    let mut lines = text.lines();
    if !lines.any(|line| line == HEADING) {
        return Ok(None);
    }
    let again = lines.clone().any(|line| line == HEADING);
    let body: Vec<_> = lines.take_while(|line| !line.starts_with("## ")).collect();
    let body = body.join("\n").trim().to_owned();
    if body.is_empty() || again {
        return Err("empty or ambiguous plan".into());
    }
    Ok(Some(body))
}
fn plan(s: &Session) -> Result<String> {
    let text = read_text(&s.repo().join(format!("{}-NOTES.md", s.launch.task)))?;
    plan_section(&text)?.ok_or_else(|| "missing plan".into())
}
// Only the last live check line counts. Every other text, and a missing plan, leaves the change
// visible.
fn observable(s: &Session) -> bool {
    !plan(s).is_ok_and(|body| {
        body.lines()
            .map(str::trim)
            .rfind(|l| l.starts_with("Live check:"))
            == Some("Live check: none: no observable behavior")
    })
}
fn directory_plan(s: &Session) -> Result<Option<String>> {
    let path = s.repo().join(format!("{}-NOTES.md", s.launch.task));
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => {
            let text = read_text(&path)?;
            plan_section(&text)
        }
    }
}
fn snapshot(s: &Session, mode: &str) -> Result<candidate::Candidate> {
    candidate::current(s).or_else(|e| {
        if mode == "diff" || (mode == "end" && s.launch.commit == "deny") {
            candidate::verify(s, &s.git(&["rev-parse", "HEAD"])?)
        } else {
            Err(e)
        }
    })
}
fn subject(s: &Session, mode: &str, prompt: &str) -> Result<String> {
    if s.launch.directory {
        if mode == "plan"
            && let Some(body) = directory_plan(s)?
        {
            return Ok(digest(body));
        }
        return Ok(digest(prompt));
    }
    if mode == "plan" {
        Ok(digest(plan(s)?))
    } else {
        s.review_id(&snapshot(s, mode)?.id)
    }
}
/// The entries of `git status` that came, left or changed, at most 20 of them.
fn changed_files(before: &[String], after: &[String]) -> String {
    let lines = |texts: &[String]| -> BTreeSet<String> {
        texts
            .iter()
            .flat_map(|t| t.lines())
            .map(Into::into)
            .collect()
    };
    let (before, after) = (lines(before), lines(after));
    let names: BTreeSet<_> = before
        .symmetric_difference(&after)
        .map(|line| line.get(3..).unwrap_or(line))
        .collect();
    let more = match names.len().saturating_sub(20) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let shown: Vec<_> = names.into_iter().take(20).collect();
    format!("files ({}{more})", shown.join(", "))
}
fn stage_name(mode: &str, failed: bool) -> &'static str {
    match (mode, failed) {
        ("plan", false) => "plan_review",
        ("plan", true) => "plan_review_failed",
        ("diff", false) => "support_review",
        ("diff", true) => "support_review_failed",
        ("security", false) => "security_review",
        ("security", true) => "security_review_failed",
        (_, false) => "end_review",
        (_, true) => "end_review_failed",
    }
}
/// The counted reviews of this kind since the last merge, or the next step when no
/// more are allowed.
fn earlier(s: &Session, mode: &str, allowed: bool) -> Result<Result<Vec<Stage>>> {
    let mut rows = crate::stage::all(s)?;
    rows.retain(|r| r.name == stage_name(mode, false) && !r.no_verdict && mode != "security");
    let mut hint = String::new();
    if !rows.is_empty() {
        match crate::deliver::github::last_merge(s) {
            Ok(merged) => rows.retain(|r| r.last_transition_at > merged),
            Err(e) => hint = format!(" {e}"),
        }
    }
    if !allowed && rows.iter().filter(|r| r.allowed_by.is_none()).count() >= LIMIT {
        return Ok(Err(format!("{NEXT}{hint}")));
    }
    Ok(Ok(rows))
}
/// Whether a stage of this session has no review left, so that a question can be open.
pub(crate) fn used_up(s: &Session) -> bool {
    crate::stage::all(s).is_ok_and(|rows| {
        ["plan", "diff", "end"].iter().any(|mode| {
            let name = stage_name(mode, false);
            rows.iter().filter(|r| r.name == name).count() >= LIMIT
        })
    })
}
/// The number in "Board question 7, pressed on the phone". One press allows one review.
fn pressed(words: &str) -> Option<u64> {
    static NUMBER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bboard question\s+#?([0-9]{1,18})\b").unwrap());
    NUMBER.captures(words)?[1].parse().ok()
}
/// Asks the operator for one more review, or takes the question of a stage that passed back.
fn ask_for_one_more(
    s: &Session,
    mode: &str,
    used: usize,
    passed: bool,
    ask: Ask,
) -> Option<String> {
    if passed {
        // A question that stays open on a stopped board allows nothing by itself.
        let _ = ask(s.repo(), Some(mode), None);
        return None;
    }
    let task = &s.launch.task;
    let action = json!({"kind":"review","target":{"task":task,"stage":mode,"used":used}});
    let name = if mode == "diff" { "support" } else { mode };
    let question = json!({
        "title": format!("Allow one more {name} review for {task}?"),
        "context": format!("The review limit is used up. {used} {name} reviews ran and the last one did not pass. One press allows exactly one more."),
        "actions": [action],
    });
    Some(match ask(s.repo(), Some(mode), Some(question)) {
        Ok(posted) => format!(
            "Board question {0} on the {1} board asks the operator for one more review. After the press take it with this expect file: {action}. Then add --allowed-by \"Board question {0}, ...\".",
            posted["number"],
            posted["board"].as_str().unwrap_or("configured")
        ),
        Err(e) => format!(
            "The board did not take the question for one more review: {e}. Ask the operator another way."
        ),
    })
}
// Never replaces a file that the clone brought.
fn private_file(checkout: &Path, name: &str, text: &str) -> Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(checkout.join(".git").join(name))
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| e.to_string())
}
// The safety stop that another model follows up. It belongs to one candidate.
fn first_stop(s: &Session, mode: &str, id: &str) -> Option<serde_json::Value> {
    let mut last: serde_json::Value = s.load(&format!("review-failure-{mode}.json")).ok()?;
    if last["subject"] != id {
        return None;
    }
    if let Some(stop) = last.get_mut("first_stop") {
        return Some(stop.take());
    }
    (last["cause"] == runner::SAFETY_STOP)
        .then(|| json!({"cause": last["cause"], "model": last["model"], "at": last["at"]}))
}
fn cost(
    s: &Session,
    mode: &str,
    selected: &crate::profile::Choice,
    took: std::time::Duration,
    mut row: serde_json::Value,
) {
    row["kind"] = json!("review");
    row["mode"] = json!(mode);
    row["tool"] = json!(selected.tool);
    row["model"] = json!(selected.model);
    crate::cost(s, took, row);
}
fn record_failure(
    s: &Session,
    mode: &str,
    id: &str,
    selected: &crate::profile::Choice,
    failure: runner::RunFailure,
) -> String {
    if !failure.spawned {
        return failure.message;
    }
    cost(
        s,
        mode,
        selected,
        failure.duration,
        json!({"verdict": null, "failure": failure.cause, "tokens": failure.tokens}),
    );
    let duration_s = failure.duration.as_secs();
    let stage = Stage {
        name: stage_name(mode, true).into(),
        waiting_on: "worker".into(),
        duration_s: Some(duration_s),
        ..Stage::default()
    };
    let stage_err = crate::stage::add(s, stage).err();
    let file = format!("review-failure-{mode}.json");
    let mut record = json!({
        "mode": mode,
        "tool": selected.tool,
        "model": selected.model,
        "effort": selected.effort,
        "subject": id,
        "cause": failure.cause,
        "error": failure.message,
        "duration_s": duration_s,
        "at": crate::now(),
    });
    if let Some(stop) = first_stop(s, mode, id) {
        record["first_stop"] = stop;
    }
    if let Some(code) = failure.exit_code {
        record["exit_code"] = json!(code);
    }
    if let Some(response) = failure.response {
        record["response"] = json!(response);
    }
    if let Some(stdout_tail) = failure.stdout_tail {
        record["stdout_tail"] = json!(stdout_tail);
    }
    if let Some(stderr_tail) = failure.stderr_tail {
        record["stderr_tail"] = json!(stderr_tail);
    }
    let log_status = match s.save(&file, &record) {
        Ok(()) => format!("log={}", s.dir.join(&file).display()),
        Err(e) => format!("log unavailable: {e}"),
    };
    match stage_err {
        Some(e) => format!(
            "{} (cause={}, {log_status}, stage unavailable: {e})",
            failure.message, failure.cause
        ),
        None => format!(
            "{} (cause={}, {log_status})",
            failure.message, failure.cause
        ),
    }
}
pub(crate) fn run(group: &Group, args: &clap::ArgMatches, ask: Ask) -> Result<serde_json::Value> {
    if group.current != 0 {
        return Err("run the combined review in the primary workspace".into());
    }
    let s = &group.primary;
    let mode = arg(args, "mode").ok_or("missing review mode")?;
    let role = match mode {
        "end" => "end_reviewer",
        "diff" | "plan" | "security" => "support",
        _ => return Err("unknown review mode".into()),
    };
    let choice = s.settings.roles.get(role).ok_or("end reviewer disabled")?;
    let worker = &s.settings.roles["worker"].tool;
    let requested;
    let choice = match arg(args, "direction") {
        None => choice,
        Some(pair) if pair == format!("{worker}-to-{}", choice.tool) => choice,
        Some(pair) if mode == "end" && pair == format!("{worker}-to-agy") => {
            let model = s.settings.tier["default"]
                .get("agy")
                .ok_or("missing agy tier")?;
            requested = crate::profile::Choice {
                tool: "agy".into(),
                tier: "default".into(),
                model: model.model.clone(),
                effort: model.effort.clone(),
            };
            &requested
        }
        _ => return Err("direction differs from pinned review route".into()),
    };
    let tool = &choice.tool;
    if s.launch.directory {
        if !matches!(mode, "plan" | "end") {
            return Err(format!("{mode} review requires a Git repository"));
        }
        if arg(args, "candidate").is_some() {
            return Err("directory session has no Git candidate".into());
        }
    }
    let words = arg(args, "allowed-by");
    if words.is_some_and(|w| w.trim().is_empty()) {
        return Err("--allowed-by needs the words of the operator".into());
    }
    if let Some(number) = words.and_then(pressed)
        && crate::stage::all(s)?
            .iter()
            .filter(|r| !r.no_verdict)
            .filter_map(|r| pressed(r.allowed_by.as_ref()?))
            .any(|used| used == number)
    {
        return Err(format!(
            "the press on board question {number} is already used, it allowed one review"
        ));
    }
    let reviewed = match earlier(s, mode, words.is_some())? {
        Ok(reviewed) => reviewed,
        Err(next) => return Ok(json!({"started": false, "next": next})),
    };
    let selected = models::select(s, choice, arg(args, "model"), arg(args, "effort"))?;
    let base_prompt = match (arg(args, "prompt-file"), arg(args, "prompt")) {
        (Some(path), None) => read_text(Path::new(path))?,
        (None, Some(text)) => text.to_string(),
        _ => return Err("supply one review prompt".into()),
    };
    let id = subject(s, mode, &base_prompt)?;
    if let Some(requested) = arg(args, "candidate")
        && requested != id
        && (mode == "plan" || requested != snapshot(s, mode)?.id)
    {
        return Err("candidate differs".into());
    }
    let mut prompt = base_prompt.clone();
    runner::catch_signals().map_err(|e| e.to_string())?;
    let scratch = Scratch::open(s)?;
    let checkout;
    let original = if s.launch.directory {
        None
    } else {
        Some(s.git(&["rev-parse", "HEAD"])?)
    };
    let mut required = BTreeSet::new();
    let mut trees = Vec::new();
    let cwd = if s.launch.directory {
        if mode == "plan"
            && let Some(body) = directory_plan(s)?
        {
            prompt.push_str(&format!("\nPlan:\n{body}"));
        }
        s.repo()
    } else if mode == "plan" {
        prompt.push_str(&format!("\nPlan:\n{}", plan(s)?));
        s.repo()
    } else {
        let mut c = snapshot(s, mode)?;
        // A verified commit has the frozen tree but a new base for the clean checkout.
        c.base
            .clone_from(original.as_ref().ok_or("missing Git HEAD")?);
        checkout = scratch.copy("primary")?;
        candidate::checkout(s, &c, &checkout)?;
        for member in s.members() {
            trees.push(snapshot(member, mode)?.tree);
        }
        let mut focus = String::new();
        if let Some(old) = reviewed
            .last()
            .map(|r| &r.trees)
            .filter(|old| !old.is_empty() && old.iter().all(|t| candidate::oid(t)))
        {
            let mut repair = String::new();
            for ((member, old), new) in s.members().zip(old).zip(&trees) {
                repair += &member.git(&["diff", "--no-ext-diff", old, new])?;
                repair.push('\n');
            }
            private_file(&checkout, REPAIR, &repair)?;
            focus = format!(
                "\nThe change had its full review. Now only its repair counts, the difference since that review in .git/{REPAIR}. Check it against the findings it repairs and report no findings about other code."
            );
        }
        prompt.push_str(&focus);
        if mode == "diff" {
            let visible = observable(s);
            if visible {
                required.insert("free_test".into());
            }
            let intro = if visible { FREE_TEST } else { EXEMPT };
            prompt = format!("{intro}\n{base_prompt}{focus}");
            if let Some(path) = arg(args, "guide") {
                let guide = read_text(Path::new(path))?;
                for (n, line) in guide.lines().enumerate() {
                    const HEADING: &str = "### Scenario ";
                    let line = line.trim();
                    if let Some(heading) = line.strip_prefix(HEADING) {
                        let (id, _) = heading.split_once(':').ok_or("missing scenario title")?;
                        let id = id.split_whitespace().collect::<Vec<_>>().join(" ");
                        if id.is_empty() || !required.insert(id) {
                            return Err("empty or duplicate scenario ID in guide".into());
                        }
                    } else if line
                        .get(..HEADING.len())
                        .is_some_and(|start| start.eq_ignore_ascii_case(HEADING))
                    {
                        return Err(format!(
                            "guide line {} needs the exact heading \"### Scenario <id>: <title>\"",
                            n + 1
                        ));
                    }
                }
                if required.len() == usize::from(visible) && s.settings.profile.stability != "low" {
                    return Err("diff guide needs at least one named scenario".into());
                }
                // Inside the prompt the guide would show the worker's view before the free test.
                // The checkout is private, readable in each reviewer sandbox and removed after the
                // run, and Git status does not list its own folder.
                private_file(&checkout, GUIDE, &guide)?;
                prompt.push_str(&format!(
                    "\nThen read the guide at .git/{GUIDE} and run its scenarios."
                ));
            } else if s.settings.profile.stability != "low" {
                return Err("diff requires guide".into());
            }
            if s.settings.profile.performance == "high" {
                let b: crate::receipt::Record = s.load("bench.json")?;
                b.check(s, "bench", &c.id)?;
                prompt.push_str(&format!(
                    "\nCheck performance against benchmark digest {}.",
                    b.output
                ));
            }
        }
        &checkout
    };
    let mut directories = Vec::new();
    for dir in args.get_many::<String>("read-dir").into_iter().flatten() {
        let path = Path::new(dir)
            .canonicalize()
            .map_err(|_| "missing read directory")?;
        if !path.is_dir() || !path.starts_with(s.repo()) {
            return Err("foreign read directory".into());
        }
        directories.push(path);
    }
    let members = s.bindings(mode)?;
    let copies = s.copies(mode, &members, &scratch, &mut prompt, &mut directories)?;
    let status = || -> Result<Vec<String>> {
        if s.launch.directory {
            return Ok(vec![directory_digest(s.repo())?]);
        }
        std::iter::once(cwd)
            .chain(copies.iter().map(PathBuf::as_path))
            .map(|path| crate::ship::git(path, &["status", "--porcelain"]))
            .collect()
    };
    let before = status()?;
    let outcome = match runner::execute(cwd, &selected, &prompt, Some(&scratch), &directories) {
        Ok(outcome) => outcome,
        Err(failure) => return Err(record_failure(s, mode, &id, &selected, *failure)),
    };
    let post_failure = |cause: &'static str, message: String| {
        record_failure(
            s,
            mode,
            &id,
            &selected,
            runner::RunFailure {
                message,
                cause,
                spawned: true,
                duration: outcome.duration,
                tokens: outcome.tokens.clone(),
                exit_code: Some(0),
                response: None,
                stdout_tail: None,
                stderr_tail: None,
            },
        )
    };
    let verify_err = |message: String| post_failure("post_verify_error", message);
    group.verify().map_err(&verify_err)?;
    let head_changed = match &original {
        Some(orig) => s.git(&["rev-parse", "HEAD"]).map_err(&verify_err)? != *orig,
        None => false,
    };
    let after = status().map_err(&verify_err)?;
    // Nothing reads a plan review but the worker, so it stays useful after a change.
    let plan_changed = mode == "plan" && subject(s, mode, &base_prompt).as_ref() != Ok(&id);
    let changed = if mode == "plan" {
        let files = (before != after).then(|| match s.launch.directory {
            true => "files in the workspace".into(),
            false => changed_files(&before, &after),
        });
        [
            plan_changed.then(|| "the plan".into()),
            head_changed.then(|| "the commit".into()),
            files,
        ]
        .into_iter()
        .flatten()
        .collect()
    } else if before != after
        || s.bindings(mode).map_err(&verify_err)? != members
        || subject(s, mode, &base_prompt).map_err(&verify_err)? != id
        || head_changed
    {
        return Err(post_failure(
            "subject_changed",
            "review subject changed".into(),
        ));
    } else {
        Vec::<String>::new()
    };
    let observed = outcome.observation;
    // A review of an older plan does not count toward the limit.
    let no_verdict =
        plan_changed || required.contains("free_test") && !observed.evidence.ran("free_test");
    let stage = Stage {
        name: stage_name(mode, false).into(),
        waiting_on: "worker".into(),
        duration_s: Some(outcome.duration.as_secs()),
        allowed_by: words.map(Into::into),
        trees,
        no_verdict,
        ..Stage::default()
    };
    crate::stage::add(s, stage).map_err(|e| post_failure("stage_record_error", e))?;
    let verdict = if observed.passed { "passed" } else { "failed" };
    let row = json!({"verdict": verdict, "failure": null, "tokens": outcome.tokens});
    cost(s, mode, &selected, outcome.duration, row);
    let tests = observed.evidence.tests(&required);
    let mut result = json!(observed);
    result["reviewer_passed"] = result["passed"].take();
    result.as_object_mut().unwrap().remove("passed");
    result["tests"] = json!(tests);
    if let Some(stop) = first_stop(s, mode, &id) {
        result["first_stop"] = stop;
    }
    if !changed.is_empty() {
        result["changed"] = json!(format!(
            "Changed while the review ran: {}. Check each finding against the present state.{}",
            changed.join(", "),
            if plan_changed {
                " This review does not count toward the limit."
            } else {
                ""
            }
        ));
    }
    result["subject"] = json!(id);
    result["members"] = json!(members);
    if let Some(orig) = original {
        result["head"] = json!(orig);
    }
    result["mode"] = json!(mode);
    result["tool"] = json!(tool);
    let spent = reviewed.iter().filter(|r| r.allowed_by.is_none()).count();
    if mode != "security" && !no_verdict && spent + usize::from(words.is_none()) >= LIMIT {
        let passed = result["reviewer_passed"] == true;
        if let Some(line) = ask_for_one_more(s, mode, reviewed.len() + 1, passed, ask) {
            result["one_more_review"] = json!(line);
        }
    }
    Ok(result)
}
