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

// A guided shell can change the clone's Git configuration or redirect Git.
fn checkout_config(path: &Path) -> Result<slop_core::api::release::Digest> {
    let git = path.join(".git");
    let config = git.join("config");
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !git.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !config.symlink_metadata().is_ok_and(|m| m.is_file())
        || ["commondir", "config.worktree"].iter().any(|name| {
            !git.join(name)
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        })
    {
        return Err("review subject changed".into());
    }
    slop_core::api::release::Digest::of(&config).map_err(|_| "review subject changed".into())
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
    let guided = mode == "diff" && tool == "claude" && args.contains_id("guide");
    if guided && args.contains_id("read-dir") {
        return Err("guided Claude diff cannot use --read-dir".into());
    }
    let id = subject(s, mode)?;
    if let Some(requested) = arg(args, "candidate")
        && requested != id
        && (mode == "plan" || requested != snapshot(s, mode)?.id)
    {
        return Err("candidate differs".into());
    }
    if h.active.contains_key(&k) {
        return matching(s, &h, mode, &id, tool)?.output();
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
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|e| e.to_string())?;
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
            if let Some(path) = arg(args, "guide") {
                let guide = read(Path::new(path), false)?;
                if guided && guide.trim().is_empty() {
                    return Err("empty Claude review guide".into());
                }
                prompt.push_str(&format!("\nGuide:\n{guide}"));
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
    let paths = || std::iter::once(cwd).chain(copies.iter().map(|d| d.path()));
    let configs = || paths().map(checkout_config).collect::<Result<Vec<_>>>();
    let expected = guided.then(configs).transpose()?;
    let status = || {
        paths()
            .map(|path| {
                if !guided {
                    return crate::ship::git(path, &["status", "--porcelain"]);
                }
                // Porcelain v2 includes staged blob IDs and the branch header records HEAD.
                crate::ship::output(
                    crate::ship::child(path, "/usr/bin/git")?
                        .env_clear()
                        .env("GIT_CONFIG_NOSYSTEM", "1")
                        .env("GIT_CONFIG_GLOBAL", "/dev/null")
                        .args([
                            "--git-dir=.git",
                            "--work-tree=.",
                            "--no-optional-locks",
                            "-c",
                            "core.fsmonitor=false",
                            "-c",
                            "core.hooksPath=/dev/null",
                            "status",
                            "--porcelain=v2",
                            "--branch",
                        ]),
                )
            })
            .collect::<Result<Vec<_>>>()
    };
    let before = status()?;
    let observed = runner::run(
        cwd,
        &selected,
        &prompt,
        false,
        &directories,
        guided.then_some(s),
    )?;
    if guided.then(configs).transpose()? != expected {
        return Err("review subject changed".into());
    }
    group.verify()?;
    if before != status()?
        || s.bindings(mode)? != members
        || subject(s, mode)? != id
        || s.git(&["rev-parse", "HEAD"])? != original
    {
        return Err("review subject changed".into());
    }
    let v = Verdict {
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
