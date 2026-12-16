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
            ("board-answer", 1),
            ("cwd", 1),
            ("direction", 1),
        ],
    },
];
pub(crate) mod models;
pub(crate) mod runner;
use crate::{Result, arg, candidate, digest, lock::Session, now, read};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Verdict {
    pub subject: String,
    pub code: i32,
    pub model: String,
    pub effort: String,
    pub tool: String,
    pub round: u32,
    pub at: i64,
    pub head: String,
    pub mode: String,
    pub owner: String,
}
#[derive(Serialize, Deserialize, Default)]
struct History {
    rounds: BTreeMap<String, Vec<Verdict>>,
    active: BTreeMap<String, Verdict>,
    exceptions: BTreeMap<String, Pickup>,
    next: BTreeMap<String, u32>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pickup {
    number: u64,
    task: String,
    run: String,
    environment: String,
    mode: String,
    round: u32,
    at: i64,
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
fn subject(s: &Session, mode: &str) -> Result<String> {
    if mode == "plan" {
        Ok(digest(plan(s)?))
    } else {
        Ok(candidate::current(s)?.id)
    }
}
fn key(mode: &str, tool: &str) -> String {
    if tool == "agy" {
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
fn exception(
    s: &Session,
    h: &mut History,
    mode: &str,
    next: u32,
    number: Option<&str>,
) -> Result<()> {
    let number = number
        .and_then(|n| n.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .ok_or("round limit reached, need a positive --board-answer")?;
    if h.exceptions.contains_key(&number.to_string()) {
        return Err("board answer already used".into());
    }
    let pickup: Pickup = s.load(&format!("pickup-{number}.json"))?;
    if pickup.number != number
        || pickup.task != s.launch.task
        || pickup.environment != s.launch.environment
        || pickup.run != s.launch.run
        || pickup.mode != mode
        || pickup.round != next
        || pickup.at <= 0
        || pickup.at > now()
    {
        return Err("foreign board pickup or wrong round".into());
    }
    h.exceptions.insert(number.to_string(), pickup);
    Ok(())
}
fn landed(s: &Session, v: &Verdict) -> bool {
    let base = s
        .git(&["symbolic-ref", "-q", "refs/remotes/origin/HEAD"])
        .ok()
        .filter(|r| r.starts_with("refs/remotes/origin/"))
        .unwrap_or_else(|| "refs/remotes/origin/main".into());
    candidate::oid(&v.head)
        && s.git(&["merge-base", "--is-ancestor", &v.head, &base])
            .is_ok()
}
fn replace(
    s: &Session,
    mode: &str,
    k: &str,
    args: &clap::ArgMatches,
    mut h: History,
) -> Result<serde_json::Value> {
    let Some(old) = h.active.remove(k) else {
        return Ok(serde_json::json!({"next_round":h.next.get(k).copied().unwrap_or(1)}));
    };
    if old.owner != s.binding() || old.mode != mode {
        return Err("foreign review".into());
    }
    let diff = key("diff", &old.tool);
    let landed_diff = if mode == "diff" {
        Some(&old)
    } else {
        h.active.get(&diff).or_else(|| h.rounds.get(&diff)?.last())
    };
    let reset = landed_diff.is_some_and(|v| {
        v.at >= old.at
            && landed(s, v)
            && candidate::oid(&old.head)
            && s.git(&["merge-base", "--is-ancestor", &old.head, &v.head])
                .is_ok()
    });
    let next = if reset {
        1
    } else {
        old.round.checked_add(1).ok_or("round overflow")?
    };
    let answer = arg(args, "board-answer");
    if next > cap(s, mode) {
        exception(s, &mut h, mode, next, answer)?;
    } else if answer.is_some() {
        return Err("board answer not required".into());
    }
    h.next.insert(k.into(), next);
    h.rounds.entry(k.into()).or_default().push(old);
    s.save("reviews.json", &h)?;
    Ok(serde_json::json!({"next_round":next}))
}
pub fn require(s: &Session, mode: &str, id: &str) -> Result<()> {
    let h = history(s)?;
    let role = if mode == "diff" {
        "end_reviewer"
    } else {
        "support"
    };
    let tool = &s.settings.roles.get(role).ok_or("review disabled")?.tool;
    let v = h
        .active
        .get(&key(mode, tool))
        .ok_or_else(|| format!("missing {mode} review"))?;
    if v.owner != s.binding() || v.subject != id || v.mode != mode || v.tool != *tool {
        return Err(format!("foreign {mode} review"));
    }
    if v.code != 0 {
        return Err(format!("failed {mode} review"));
    }
    Ok(())
}
pub fn require_plan(s: &Session) -> Result<()> {
    require(s, "plan", &subject(s, "plan")?)
}

pub fn run(s: &Session, args: &clap::ArgMatches, replacing: bool) -> Result<serde_json::Value> {
    let mode = arg(args, "mode").ok_or("missing review mode")?;
    let role = match mode {
        "diff" => "end_reviewer",
        "plan" => "support",
        "security" if s.settings.profile.security == "high" => "support",
        _ => return Err("review mode unavailable for this profile".into()),
    };
    let choice = s.settings.roles.get(role).ok_or("end reviewer disabled")?;
    let tool = &choice.tool;
    if let Some(direction) = arg(args, "direction")
        && direction != format!("{}-to-{tool}", s.settings.roles["worker"].tool)
    {
        return Err("direction differs from pinned review route".into());
    }
    let k = key(mode, tool);
    let mut h = history(s)?;
    if replacing {
        return replace(s, mode, &k, args, h);
    }
    let id = subject(s, mode)?;
    if let Some(saved) = h.active.get(&k) {
        require(s, mode, &id)?;
        return Ok(serde_json::json!(saved));
    }
    let round = h.next.remove(&k).unwrap_or(1);
    if round > cap(s, mode)
        && !h.exceptions.values().any(|e| {
            e.round == round && e.mode == mode && e.task == s.launch.task && e.run == s.launch.run
        })
    {
        return Err("round not authorized".into());
    }
    let selected = models::select(s, choice, arg(args, "model"), arg(args, "effort"))?;
    let mut prompt = match (arg(args, "prompt-file"), arg(args, "prompt")) {
        (Some(path), None) => read(Path::new(path), false)?,
        (None, Some(text)) => text.to_string(),
        _ => return Err("supply one review prompt".into()),
    };
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let cwd = if mode == "plan" {
        prompt.push_str(&format!("\nPlan:\n{}", plan(s)?));
        s.repo()
    } else {
        let c = candidate::current(s)?;
        if let Some(requested) = arg(args, "candidate")
            && requested != id
        {
            return Err("candidate differs".into());
        }
        candidate::checkout(s, &c, scratch.path())?;
        if mode == "diff" {
            if let Some(path) = arg(args, "guide") {
                prompt.push_str(&format!("\nGuide:\n{}", read(Path::new(path), false)?));
            } else if s.settings.profile.stability != "low" {
                return Err("diff requires guide".into());
            }
            if s.settings.profile.performance == "high" {
                let b: crate::receipt::Record = s.load("bench.json")?;
                b.check(s, "bench", &id)?;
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
    let before = crate::ship::git(cwd, &["status", "--porcelain"])?;
    let observed = runner::execute(cwd, &selected, &prompt, false, &directories)?;
    if before != crate::ship::git(cwd, &["status", "--porcelain"])? || subject(s, mode)? != id {
        return Err("review subject changed".into());
    }
    let v = Verdict {
        subject: id,
        code: i32::from(!observed.passed),
        model: observed.model,
        effort: observed.effort,
        tool: tool.clone(),
        round,
        at: now(),
        head: {
            let head = s.git(&["rev-parse", "HEAD"])?;
            if mode == "diff"
                && s.git(&[
                    "merge-base",
                    "--is-ancestor",
                    &head,
                    "refs/remotes/origin/HEAD",
                ])
                .is_ok()
            {
                String::new()
            } else {
                head
            }
        },
        mode: mode.into(),
        owner: s.binding(),
    };
    h.active.insert(k, v.clone());
    s.save("reviews.json", &h)?;
    crate::stage::mark(
        s,
        if mode == "plan" {
            "plan_review"
        } else {
            "end_review"
        },
        round,
        "worker",
    )?;
    if v.code != 0 {
        return Err(format!("failed {mode} review"));
    }
    Ok(serde_json::json!(v))
}
