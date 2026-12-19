use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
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
        ],
    },
    Command {
        path: &["review", "replace"],
        flags: &[
            ("mode", 1),
            ("status", 0),
            ("board-answer", 1),
            ("manager-answer", 1),
            ("cwd", 1),
            ("direction", 1),
        ],
    },
];
mod evidence;
mod manager;
pub(crate) mod members;
use members::{Binding, Group};
mod pickup;
mod rounds;
pub use pickup::PendingPickup;
use pickup::Pickup;
use rounds::next_round;
pub(crate) mod models;
pub(crate) mod runner;
use crate::{Result, arg, candidate, digest, lock::Session, now, read};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Verdict {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guide_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    members: Vec<Binding>,
    pub subject: String,
    pub code: i32,
    pub model: String,
    pub effort: String,
    pub tool: String,
    pub round: u32,
    pub at: i64,
    pub head: String,
    #[serde(default)]
    pub default_tip: String,
    pub mode: String,
    pub owner: String,
    #[serde(flatten, deserialize_with = "evidence::replay")]
    evidence: evidence::Evidence,
}
impl Verdict {
    fn output(&self) -> Result<serde_json::Value> {
        if self.code != 0 {
            return Err(format!(
                "failed {} review: {}",
                self.mode,
                serde_json::json!(self.evidence)
            ));
        }
        Ok(serde_json::json!(self))
    }
}
#[derive(Serialize, Deserialize, Default)]
struct History {
    rounds: BTreeMap<String, Vec<Verdict>>,
    active: BTreeMap<String, Verdict>,
    exceptions: BTreeMap<String, Pickup>,
    next: BTreeMap<String, u32>,
}
fn history(s: &Session) -> Result<History> {
    if s.dir
        .join("reviews.json")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        s.load("reviews.json")
    } else {
        Ok(History::default())
    }
}
fn plan(s: &Session) -> Result<String> {
    let text = read(&s.repo().join(format!("{}-NOTES.md", s.launch.task)), false)?;
    let mut parts = text.split("\n## Plan\n");
    parts.next();
    let body = parts
        .next()
        .ok_or("missing plan")?
        .split("\n## ")
        .next()
        .unwrap_or("")
        .trim();
    if body.is_empty() || parts.next().is_some() {
        return Err("empty or ambiguous plan".into());
    }
    Ok(body.into())
}
fn snapshot(s: &Session, mode: &str) -> Result<candidate::Candidate> {
    candidate::current(s).or_else(|e| {
        if mode == "end" && s.launch.commit == "deny" {
            candidate::verify(s, &s.git(&["rev-parse", "HEAD"])?)
        } else {
            Err(e)
        }
    })
}
fn subject(s: &Session, mode: &str) -> Result<String> {
    if mode == "plan" {
        Ok(digest(plan(s)?))
    } else {
        s.review_id(&snapshot(s, mode)?.id)
    }
}
const NEON: &str = "end:agy";

fn key(s: &Session, mode: &str, tool: &str) -> String {
    // Preserve the history and round limit of sessions already pinned to agy.
    if mode == "end" && tool == "agy" && s.settings.roles["end_reviewer"].tool != "agy" {
        NEON.into()
    } else if tool == "agy" {
        format!("{mode}-agy")
    } else {
        mode.into()
    }
}
fn cap(s: &Session, mode: &str) -> u32 {
    if mode == "plan" && s.settings.profile.speed == "high" {
        1
    } else {
        s.settings.profile.review.max_rounds.into()
    }
}
fn replace(
    s: &Session,
    mode: &str,
    k: &str,
    args: &clap::ArgMatches,
    mut h: History,
) -> Result<serde_json::Value> {
    let answer = arg(args, "board-answer");
    let chat = arg(args, "manager-answer");
    if args.get_flag("status") {
        if answer.is_some() || chat.is_some() {
            return Err("--status only inspects the review, omit approval flags".into());
        }
        return pickup::status(s, &h, mode, k);
    }
    if answer.is_some() && chat.is_some() {
        return Err("supply one approval".into());
    }
    if answer
        .and_then(|n| n.parse::<u64>().ok())
        .is_some_and(|n| h.exceptions.contains_key(&n.to_string()))
    {
        return Err("board answer already used".into());
    }
    let Some(old) = h.active.remove(k) else {
        if answer.is_some() || chat.is_some() {
            return Err("no active review".into());
        }
        return Ok(serde_json::json!({"next_round":h.next.get(k).copied().unwrap_or(1)}));
    };
    if old.owner != s.binding() || old.mode != mode {
        return Err("foreign review".into());
    }
    let next = next_round(s, &h, &old)?;
    if next > cap(s, mode) {
        if answer.is_some() {
            pickup::consume(s, &mut h, &old, next, answer)?;
        } else {
            manager::approve(s, &mut h, &old, next, chat)?;
        }
    } else if answer.is_some() || chat.is_some() {
        return Err("approval not required".into());
    }
    h.next.insert(k.into(), next);
    h.rounds.entry(k.into()).or_default().push(old);
    s.save("reviews.json", &h)?;
    Ok(serde_json::json!({"next_round":next}))
}
fn pinned<'a>(s: &'a Session, mode: &str) -> Result<&'a str> {
    Ok(&s
        .settings
        .roles
        .get(role(s, mode)?)
        .ok_or("review disabled")?
        .tool)
}

fn matching<'a>(
    s: &Session,
    h: &'a History,
    mode: &str,
    id: &str,
    tool: &str,
) -> Result<&'a Verdict> {
    let v = h
        .active
        .get(&key(s, mode, tool))
        .ok_or_else(|| format!("missing {mode} review"))?;
    if mode == "end" {
        let c = snapshot(s, mode)?;
        if c.tree == s.git(&["rev-parse", "HEAD^{tree}"])?
            && v.head != s.git(&["rev-parse", "HEAD"])?
        {
            return Err("foreign end review".into());
        }
    }
    if v.members != s.bindings(mode)? {
        return Err(format!(
            "review members changed, check slop candidate status in each workspace and use slop review replace --mode {mode} --status in the primary"
        ));
    }
    if v.owner != s.binding() || v.subject != id || v.mode != mode || v.tool != tool {
        return Err(format!("foreign {mode} review"));
    }
    Ok(v)
}
pub fn require(s: &Session, mode: &str, id: &str) -> Result<()> {
    if matching(s, &history(s)?, mode, id, pinned(s, mode)?)?.code != 0 {
        return Err(format!("failed {mode} review"));
    }
    Ok(())
}
pub fn require_plan(s: &Session) -> Result<()> {
    require(s, "plan", &subject(s, "plan")?)
}

fn role(s: &Session, mode: &str) -> Result<&'static str> {
    Ok(match mode {
        "end" => "end_reviewer",
        "diff" if s.settings.end_review == "disabled" => return Err("review disabled".into()),
        "diff" | "plan" => "support",
        "security" if s.settings.profile.security == "high" => "support",
        _ => return Err("review mode unavailable for this profile".into()),
    })
}

pub(crate) fn private_dir(guided: bool) -> Result<tempfile::TempDir> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let root = if guided {
        // A private leaf under a replaceable caller TMPDIR is insufficient.
        let root = Path::new("/tmp")
            .canonicalize()
            .map_err(|_| "missing /tmp")?;
        let meta = root.metadata().map_err(|_| "missing /tmp")?;
        if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o1000 == 0 {
            return Err("unsafe review temp root".into());
        }
        root
    } else {
        std::env::temp_dir()
    };
    tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(root)
        .map_err(|e| e.to_string())
}

const CHANGED: &str = "review subject changed";

// A fresh checkout can link to files under a generated directory. There
// must be no existing entry there that could redirect the remaining path.
fn missing_output(root: &Path, mut parent: &Path, link: &Path) -> bool {
    use std::path::Component::{Normal, ParentDir};
    let mut parts = link.components().peekable();
    while parts.next_if_eq(&ParentDir).is_some() {
        if parent == root {
            return false;
        }
        let Some(up) = parent.parent() else {
            return false;
        };
        parent = up;
    }
    let Some(Normal(dir)) = parts.next() else {
        return false;
    };
    parent == root
        && parts.peek().is_some()
        && parts.all(|part| matches!(part, Normal(_)))
        && root
            .join(dir)
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

// Compare actual bytes, including line endings that Git attributes can normalize.
fn raw_file(root: &Path, name: &str) -> Result<(u32, String)> {
    use slop_core::api::release::Digest;
    use std::os::unix::fs::MetadataExt;
    let path = root.join(name);
    let parent = path.parent().ok_or(CHANGED)?;
    if !parent.starts_with(root) || parent.canonicalize().as_deref().ok() != Some(parent) {
        return Err(CHANGED.into());
    }
    let meta = path.symlink_metadata().map_err(|_| CHANGED)?;
    let hash = if meta.is_symlink() {
        // A foreground check may follow a tracked link before verdict masking.
        let link = path.read_link().map_err(|_| CHANGED)?;
        if link.is_absolute() {
            return Err(CHANGED.into());
        }
        let contained = match path.canonicalize() {
            Ok(target) => target.starts_with(root),
            Err(e) => {
                e.kind() == std::io::ErrorKind::NotFound && missing_output(root, parent, &link)
            }
        };
        if !contained {
            return Err(CHANGED.into());
        }
        digest(link.as_os_str().as_encoded_bytes())
    } else if !meta.is_file() {
        return Err(CHANGED.into());
    } else if meta.len() == 0 {
        digest([])
    } else {
        Digest::of(&path).map_err(|_| CHANGED)?.as_str().to_owned()
    };
    Ok((meta.mode(), hash))
}

// Never ask Git to interpret a reviewer's replacement config or redirected gitdir.
fn clone_config(root: &Path) -> Result<BTreeMap<&'static str, (u32, String)>> {
    let git = root.canonicalize().map_err(|_| CHANGED)?.join(".git");
    let mut files = BTreeMap::new();
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !git.symlink_metadata().is_ok_and(|m| m.is_dir())
        || ["HEAD", "index"]
            .iter()
            .any(|name| !git.join(name).symlink_metadata().is_ok_and(|m| m.is_file()))
    {
        return Err(CHANGED.into());
    }
    for name in [
        "config",
        "info/exclude",
        "info/attributes",
        "commondir",
        "config.worktree",
        "objects/info/alternates",
    ] {
        match git.join(name).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && name != "config" => (),
            Ok(m)
                if m.is_file() && matches!(name, "config" | "info/exclude" | "info/attributes") =>
            {
                files.insert(name, raw_file(&git, name)?);
            }
            _ => return Err(CHANGED.into()),
        }
    }
    Ok(files)
}

pub(crate) fn git_env(cmd: &mut std::process::Command) {
    cmd.env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env("GIT_CONFIG_COUNT", "0");
}

pub(crate) fn review_git(root: &Path) -> Result<std::process::Command> {
    let mut cmd = crate::ship::child(root, "/usr/bin/git")?;
    git_env(&mut cmd);
    cmd.args([
        "--no-replace-objects",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
    ]);
    Ok(cmd)
}

fn guided_status(root: &Path, tree: &str) -> Result<(String, Vec<(u32, String)>)> {
    // Rebuild the index so cached stat data and skip/assume flags cannot hide edits.
    let scratch = private_dir(true)?;
    let git = |args: &[&str]| {
        crate::ship::output(
            review_git(root)?
                .env("GIT_INDEX_FILE", scratch.path().join("index"))
                .args(args),
        )
    };
    git(&["read-tree", tree])?;
    // The clone does not initialize submodules. Never run Git inside a populated one.
    let entries = git(&["ls-files", "-z", "--format=%(objectmode) %(path)"])?;
    let root = root.canonicalize().map_err(|_| CHANGED)?;
    let mut tracked = Vec::new();
    for entry in entries.split_terminator('\0') {
        let (mode, name) = entry.split_once(' ').ok_or(CHANGED)?;
        if mode == "160000" {
            let path = root.join(name);
            if !path.symlink_metadata().is_ok_and(|m| m.is_dir())
                || !path.read_dir().is_ok_and(|mut dir| dir.next().is_none())
            {
                return Err(CHANGED.into());
            }
        } else {
            tracked.push(raw_file(&root, name)?);
        }
    }
    Ok((
        git(&["status", "--porcelain", "--ignore-submodules=all"])?,
        tracked,
    ))
}

pub(crate) fn run(
    group: &Group,
    args: &clap::ArgMatches,
    replacing: bool,
) -> Result<serde_json::Value> {
    if group.current != 0 {
        return Err("run the combined review in the primary workspace".into());
    }
    let s = &group.primary;
    let mode = arg(args, "mode").ok_or("missing review mode")?;
    let role = role(s, mode)?;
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
    let k = key(s, mode, tool);
    let mut h = history(s)?;
    if replacing {
        return replace(s, mode, &k, args, h);
    }
    let id = subject(s, mode)?;
    if let Some(requested) = arg(args, "candidate")
        && requested != id
        && (mode == "plan" || requested != snapshot(s, mode)?.id)
    {
        return Err("candidate differs".into());
    }
    let mut guide = None;
    let mut guide_digest = None;
    let mut purpose = runner::Purpose::Review;
    // Claude needs the guide and launch policy even when replaying a verdict.
    if mode == "diff" && (tool == "claude" || !h.active.contains_key(&k)) {
        if let Some(path) = arg(args, "guide") {
            let text = read(Path::new(path), false)?;
            if tool == "claude" {
                if text.trim().is_empty() {
                    return Err("empty Claude review guide".into());
                }
                if args.contains_id("read-dir") {
                    return Err("guided Claude review cannot add workspace directories".into());
                }
                purpose = runner::guided_claude(s)?;
                guide_digest = Some(digest(&text));
            }
            guide = Some(text);
        } else if s.settings.profile.stability != "low" {
            return Err("diff requires guide".into());
        }
    }
    if h.active.contains_key(&k) {
        let saved = matching(s, &h, mode, &id, tool)?;
        if saved.guide_digest != guide_digest {
            return Err("review guide changed, use slop review replace --mode diff".into());
        }
        return saved.output();
    }
    let round = h.next.remove(&k).unwrap_or(1);
    if round > cap(s, mode) && !pickup::authorized(s, &h, &k, round)? {
        return Err("round not authorized".into());
    }
    let budget = evidence::available(&h)?;
    let selected = models::select(s, choice, arg(args, "model"), arg(args, "effort"))?;
    let mut prompt = match (arg(args, "prompt-file"), arg(args, "prompt")) {
        (Some(path), None) => read(Path::new(path), false)?,
        (None, Some(text)) => text.to_string(),
        _ => return Err("supply one review prompt".into()),
    };
    let scratch = private_dir(s.guided_claude)?;
    let original = s.git(&["rev-parse", "HEAD"])?;
    let mut head = original.clone();
    let default_tip = rounds::default_tip(s).unwrap_or_else(|| s.launch.baseline.clone());
    let cwd = if mode == "plan" {
        prompt.push_str(&format!("\nPlan:\n{}", plan(s)?));
        s.repo()
    } else {
        let mut c = snapshot(s, mode)?;
        // A verified commit has the frozen tree but a new base for the clean checkout.
        c.base.clone_from(&head);
        candidate::checkout(s, &c, scratch.path())?;
        // A base commit cannot prove landing of uncommitted changes.
        if matches!(mode, "diff" | "end")
            && ((mode == "diff" && rounds::ancestor(s, &head, &default_tip))
                || c.tree != s.git(&["rev-parse", "HEAD^{tree}"])?)
        {
            head.clear();
        }
        if mode == "diff" {
            if let Some(guide) = guide {
                prompt.push_str(&format!("\nGuide:\n{guide}"));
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
    let guided = guide_digest.is_some();
    let paths = || std::iter::once(cwd).chain(copies.iter().map(|d| d.path()));
    let configs = || paths().map(clone_config).collect::<Result<Vec<_>>>();
    let controls = guided.then(configs).transpose()?;
    // A commit can leave a clean copy. Restaging can keep the same status.
    let revisions = || {
        paths()
            .map(|path| {
                let git = |args: &[&str]| crate::ship::output(review_git(path)?.args(args));
                Ok((git(&["rev-parse", "HEAD"])?, git(&["write-tree"])?))
            })
            .collect::<Result<Vec<_>>>()
    };
    let expected = guided.then(revisions).transpose()?;
    let status = || {
        paths()
            .enumerate()
            .map(|(i, path)| match &expected {
                Some(trees) => guided_status(path, &trees[i].1),
                None => Ok((
                    crate::ship::git(path, &["status", "--porcelain"])?,
                    Vec::new(),
                )),
            })
            .collect::<Result<Vec<_>>>()
    };
    let before = status()?;
    let observed = runner::execute(cwd, &selected, &prompt, purpose, &directories)?;
    group.verify()?;
    if controls != guided.then(configs).transpose()?
        || expected != guided.then(revisions).transpose()?
        || before != status()?
        || s.bindings(mode)? != members
        || subject(s, mode)? != id
        || s.git(&["rev-parse", "HEAD"])? != original
    {
        return Err("review subject changed".into());
    }
    let v = Verdict {
        guide_digest,
        members,
        subject: id,
        code: i32::from(!observed.passed),
        model: observed.model,
        effort: observed.effort,
        tool: tool.clone(),
        round,
        at: now(),
        head,
        default_tip,
        mode: mode.into(),
        owner: s.binding(),
        evidence: observed.evidence.fit(budget),
    };
    h.active.insert(k, v.clone());
    s.save("reviews.json", &h)?;
    crate::stage::mark(
        s,
        match mode {
            "plan" => "plan_review",
            "diff" => "support_review",
            "security" => "security_review",
            _ => "end_review",
        },
        round,
        "worker",
    )?;
    v.output()
}
