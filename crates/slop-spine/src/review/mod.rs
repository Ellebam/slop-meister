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
        ("serious", 1),
    ],
}];
mod evidence;
pub(crate) mod members;
pub(crate) mod models;
pub(crate) mod runner;
use crate::{Result, arg, candidate, digest, lock::Session, read_text, stage::Stage};
use members::Group;
pub use runner::redact;
use serde_json::json;
use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const FREE_TEST: &str = "First do a free test. Until it is done, do not open the guide, the diff or the source. From the goal and the access below, use the running product as its user would and try to break it. Choose your own inputs and order of steps. Report everything that is wrong, confusing or annoying as a finding with the exact input and what you saw. Report the free test as scenario free_test, as could_not_run when you did not use the running product.";
const GUIDE: &str = "support-guide.md";
const REPAIR: &str = "repair.diff";
const SERIOUS: &str = "crisis, private-data, secrets, approvals, data-loss";
const NEXT: &str = "This review is used up for the task. No reviewer started, and this is no approval. If a fault about help in a crisis, private data, secrets, approvals, or deleting or losing work is still open, do not ship, mail your manager. Otherwise repair once, run the affected tests, list what stays open as known limits and deliver.";
const EXEMPT: &str = "The plan says that this change has no observable behavior. If the diff does change something a user sees or an AI reply, report that as a finding.";

fn directory_digest(root: &Path) -> Result<String> {
    use std::os::unix::fs::MetadataExt;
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
    let mut parts = text.split("\n## Plan\n");
    parts.next();
    let Some(section) = parts.next() else {
        return Ok(None);
    };
    let body = section.split("\n## ").next().unwrap_or("").trim();
    if body.is_empty() || parts.next().is_some() {
        return Err("empty or ambiguous plan".into());
    }
    Ok(Some(body.into()))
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
/// How many reviews of a kind a task gets, without a number for the uncounted ones.
fn allowed(mode: &str, serious: bool) -> Option<usize> {
    match (mode, serious) {
        ("diff", _) | ("end", false) => Some(1),
        ("end", true) => Some(3),
        _ => None,
    }
}
/// The trees each counted review of this kind saw since the last merge, or the next step when no
/// more are allowed.
fn earlier(s: &Session, mode: &str, serious: bool) -> Result<Result<Vec<Vec<String>>>> {
    let Some(limit) = allowed(mode, serious) else {
        return Ok(Ok(Vec::new()));
    };
    let mut rows = crate::stage::all(s)?;
    rows.retain(|r| r.name == stage_name(mode, false) && !r.no_verdict);
    let mut hint = String::new();
    if !rows.is_empty() {
        match crate::deliver::github::last_merge(s) {
            Ok(merged) => rows.retain(|r| r.last_transition_at > merged),
            Err(e) => hint = format!(" {e}"),
        }
    }
    if rows.len() < limit {
        return Ok(Ok(rows.into_iter().map(|r| r.trees).collect()));
    }
    let more = (Some(rows.len()) < allowed(mode, true)).then(|| format!(" A repair of such a fault can get another end review with --serious and one of {SERIOUS}."));
    let more = more.unwrap_or_default();
    Ok(Err(format!("{NEXT}{more}{hint}")))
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
fn record_failure(
    s: &Session,
    mode: &str,
    selected: &crate::profile::Choice,
    failure: runner::RunFailure,
) -> String {
    if !failure.spawned {
        return failure.message;
    }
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
        "cause": failure.cause,
        "error": failure.message,
        "duration_s": duration_s,
        "at": crate::now(),
    });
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
pub(crate) fn run(group: &Group, args: &clap::ArgMatches) -> Result<serde_json::Value> {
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
    let serious = arg(args, "serious");
    if serious.is_some_and(|kind| mode != "end" || !SERIOUS.split(", ").any(|k| k == kind)) {
        return Err(format!(
            "use --serious only with --mode end and one of {SERIOUS}"
        ));
    }
    let reviewed = match earlier(s, mode, serious.is_some())? {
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
    let scratch = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()
        .map_err(|e| e.to_string())?;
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
        candidate::checkout(s, &c, scratch.path())?;
        for member in s.members() {
            trees.push(snapshot(member, mode)?.tree);
        }
        if mode == "end"
            && let Some(old) = reviewed
                .last()
                .filter(|old| !old.is_empty() && old.iter().all(|t| candidate::oid(t)))
        {
            let mut repair = String::new();
            for ((member, old), new) in s.members().zip(old).zip(&trees) {
                repair += &member.git(&["diff", "--no-ext-diff", old, new])?;
                repair.push('\n');
            }
            private_file(scratch.path(), REPAIR, &repair)?;
            prompt = format!(
                "The change had its full review. Look only at its repair in .git/{REPAIR}, the difference since that review, and check it against the findings below. Report no findings about other code.\n{base_prompt}"
            );
        }
        if mode == "diff" {
            let visible = observable(s);
            if visible {
                required.insert("free_test".into());
            }
            let intro = if visible { FREE_TEST } else { EXEMPT };
            prompt = format!("{intro}\n{base_prompt}");
            if let Some(path) = arg(args, "guide") {
                let guide = read_text(Path::new(path))?;
                for line in guide.lines() {
                    if let Some(heading) = line.trim().strip_prefix("### Scenario ") {
                        let (id, _) = heading.split_once(':').ok_or("missing scenario title")?;
                        let id = id.split_whitespace().collect::<Vec<_>>().join(" ");
                        if id.is_empty() || !required.insert(id) {
                            return Err("empty or duplicate scenario ID in guide".into());
                        }
                    }
                }
                if required.len() == usize::from(visible) && s.settings.profile.stability != "low" {
                    return Err("diff guide needs at least one named scenario".into());
                }
                // Inside the prompt the guide would show the worker's view before the free test.
                // The checkout is private, readable in each reviewer sandbox and removed after the
                // run, and Git status does not list its own folder.
                private_file(scratch.path(), GUIDE, &guide)?;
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
        scratch.path()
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
    let copies = s.copies(mode, &members, &mut prompt, &mut directories)?;
    let status = || -> Result<Vec<String>> {
        if s.launch.directory {
            return Ok(vec![directory_digest(s.repo())?]);
        }
        std::iter::once(cwd)
            .chain(copies.iter().map(|d| d.path()))
            .map(|path| crate::ship::git(path, &["status", "--porcelain"]))
            .collect()
    };
    let before = status()?;
    let outcome = match runner::execute(cwd, &selected, &prompt, Some(s), &directories) {
        Ok(outcome) => outcome,
        Err(failure) => return Err(record_failure(s, mode, &selected, *failure)),
    };
    let post_failure = |cause: &'static str, message: String| {
        record_failure(
            s,
            mode,
            &selected,
            runner::RunFailure {
                message,
                cause,
                spawned: true,
                duration: outcome.duration,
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
    if before != status().map_err(&verify_err)?
        || s.bindings(mode).map_err(&verify_err)? != members
        || subject(s, mode, &base_prompt).map_err(&verify_err)? != id
        || head_changed
    {
        return Err(post_failure(
            "subject_changed",
            "review subject changed".into(),
        ));
    }
    let observed = outcome.observation;
    let stage = Stage {
        name: stage_name(mode, false).into(),
        waiting_on: "worker".into(),
        duration_s: Some(outcome.duration.as_secs()),
        serious: serious.map(Into::into),
        trees,
        no_verdict: required.contains("free_test") && !observed.evidence.ran("free_test"),
        ..Stage::default()
    };
    crate::stage::add(s, stage).map_err(|e| post_failure("stage_record_error", e))?;
    let tests = observed.evidence.tests(required);
    let mut result = json!(observed);
    result["reviewer_passed"] = result["passed"].take();
    result.as_object_mut().unwrap().remove("passed");
    result["tests"] = json!(tests);
    result["subject"] = json!(id);
    result["members"] = json!(members);
    if let Some(orig) = original {
        result["head"] = json!(orig);
    }
    result["mode"] = json!(mode);
    result["tool"] = json!(tool);
    Ok(result)
}
