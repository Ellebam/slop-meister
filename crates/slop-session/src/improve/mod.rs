//! Tries one change for one repeated problem and keeps it only when its numbers are better.
use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["improve", "run"],
        flags: &[("run", 1), ("config", 1)],
    },
    Command {
        path: &["improve", "settle"],
        flags: &[],
    },
    Command {
        path: &["improve", "status"],
        flags: &[],
    },
    Command {
        path: &["improve", "suite"],
        flags: &[("setup", 1), ("case", 1), ("runs", 1), ("keep", 1)],
    },
];

mod case;
mod numbers;
mod question;
mod record;
mod suite;
mod trial;

use crate::board::desk::{Answer, Desk};
use case::Case;
use clap::ArgMatches;
use record::{Current, Record, Stage, Store};
use serde::Deserialize;
use serde_json::{Value, json};
use slop_core::api::{hex, paths};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

const FILE: &str = "improve.json";

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Limits {
    enabled: bool,
    max_tokens: u64,
    max_minutes: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            enabled: true,
            max_tokens: 1_500_000,
            max_minutes: 20,
        }
    }
}

fn home() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home.filter(|h| h.is_absolute())
        .ok_or_else(|| "missing home".into())
}

fn settings(home: &Path) -> Result<PathBuf, String> {
    let paths = paths::Paths::new(home).map_err(|e| e.to_string())?;
    Ok(paths.config().join(FILE))
}

fn limits(file: &Path) -> Result<Limits, String> {
    let bad = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let limits: Limits = match paths::read_mode(file, 4096, 0o022) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| bad(&e))?,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // The missing file may be the one that switched everything off.
            if file.ancestors().any(|p| p.is_symlink() && !p.exists()) {
                return Err(bad(
                    &"a link to nothing, so nobody knows if improvements are on",
                ));
            }
            Limits::default()
        }
        Err(e) => return Err(bad(&e)),
    };
    if limits.enabled && (limits.max_tokens == 0 || limits.max_minutes == 0) {
        return Err(bad(
            &"max_tokens and max_minutes must be at least 1. To switch improvements off, set enabled to false",
        ));
    }
    Ok(limits)
}

/// Off means that nothing is tried, asked or changed.
fn enabled() -> Result<(PathBuf, Limits), String> {
    let home = home()?;
    let file = settings(&home)?;
    let limits = limits(&file)?;
    if !limits.enabled {
        return Err(format!(
            "improvements are switched off in {}",
            file.display()
        ));
    }
    Ok((home, limits))
}

fn compare(case: &Case, dir: &Path, limits: &Limits) -> Result<(Value, numbers::Verdict), String> {
    let client = trial::Client::worker()?;
    let trial = trial::run(case, dir, &client, limits)?;
    let verdict = numbers::judge(case.number, &trial.old, &trial.new);
    let round = json!({
        "at": crate::launch::timestamp_utc(time::OffsetDateTime::now_utc()),
        "problem": case.problem,
        "target": case.target,
        "result": if verdict.dropped.is_some() { "dropped" } else { "clear gain" },
        "reason": verdict.dropped,
        "number": case.number,
        "old": numbers::side(&trial.old),
        "new": numbers::side(&trial.new),
        "chance": verdict.chance,
        "model": trial.model.unwrap_or(client.model),
        "cost": {"tokens": trial.tokens, "seconds": trial.seconds, "runs_without_numbers": trial.unknown},
    });
    Ok((round, verdict))
}

/// Writes exactly the text of the question, when the file is still the one it showed.
fn apply(current: &Current, back: bool) -> Result<&'static str, String> {
    let case = &current.case;
    // A moved file must not hold up every later round.
    let Ok(found) = case::target(&case.target) else {
        return Ok("the file is no longer in its place, so nothing was written");
    };
    let digest = hex::sha256(&found);
    if digest == current.after {
        return Ok("applied");
    }
    if digest != current.before {
        return Ok("the file changed since the question, so nothing was written");
    }
    let after = if back {
        case::replace(&found, &case.new, &case.old)?
    } else {
        case.change()?.1
    };
    if hex::sha256(&after) != current.after {
        return Err("the change differs from the question, so nothing was written".into());
    }
    let bad = |e: std::io::Error| format!("cannot write {}: {e}", case.target.display());
    let dir = case.target.parent().ok_or("the target has no folder")?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(bad)?;
    file.write_all(after.as_bytes()).map_err(bad)?;
    let mode = fs::metadata(&case.target).map_err(bad)?.permissions();
    file.as_file().set_permissions(mode).map_err(bad)?;
    file.as_file().sync_all().map_err(bad)?;
    file.persist(&case.target).map_err(|e| bad(e.error))?;
    Ok("applied")
}

/// Posts a saved question. After a broken round the next command does it again.
fn post(store: &Store, record: &mut Record) -> Result<(), String> {
    let Some(current) = &mut record.current else {
        return Ok(());
    };
    if current.stage == Stage::Check || current.number.is_some() {
        return Ok(());
    }
    let posted = current.desk.post(&current.question)?;
    current.number = Some(posted["number"].as_u64().ok_or("no question number")?);
    current.url = posted["url"].as_str().map(str::to_owned);
    store.save(record)
}

fn close(store: &Store, record: &mut Record, outcome: &str) -> Result<(), String> {
    if let Some(mut current) = record.current.take() {
        current.round["outcome"] = outcome.into();
        record.past.push(current.round);
    }
    store.save(record)?;
    store.forget()
}

/// Takes up the answer to the open question.
fn settle(store: &Store, record: &mut Record) -> Result<Value, String> {
    post(store, record)?;
    let Some(current) = &mut record.current else {
        return Ok(json!({"next": "case"}));
    };
    let Some(number) = current.number.filter(|_| current.stage != Stage::Check) else {
        return Ok(json!({"next": "check", "problem": current.case.problem}));
    };
    let back = current.stage == Stage::AskedBack;
    let answer = match current.desk.answer(number, &current.question)? {
        Answer::Open => {
            return Ok(json!({"next": "wait", "question": number, "url": current.url}));
        }
        Answer::Gone => Value::Null,
        Answer::Given(answer) => answer,
    };
    let yes = answer["choice"] == question::YES;
    let sure = matches!(answer["source"].as_str(), Some("phone" | "mac")) && answer["note"] == "";
    let desk = current.desk.clone();
    let mut result = json!({"question": number, "note": answer["note"]});
    if !yes {
        let outcome = match (answer.is_null(), back) {
            (true, _) => "removed without an answer",
            (_, false) => "no",
            (_, true) => "kept",
        };
        result["outcome"] = outcome.into();
        result["next"] = "case".into();
        close(store, record, outcome)?;
    } else {
        let outcome = if sure {
            apply(current, back)?
        } else {
            let (old, new) = (&current.case.old, &current.case.new);
            let (old, new) = if back { (new, old) } else { (old, new) };
            result["put_in"] = json!({"file": current.case.target, "old": old, "new": new});
            "yes, for you to put in"
        };
        result["outcome"] = outcome.into();
        result["file"] = json!(current.case.target);
        let lost = outcome.starts_with("the file");
        if back || lost {
            result["next"] = "case".into();
            let prefix = if back && !lost { "taken back: " } else { "" };
            let outcome = format!("{prefix}{outcome}");
            close(store, record, &outcome)?;
        } else {
            // Not at once, so that a person can put the text in and a gain has time to fade.
            result["next"] = "later".into();
            current.stage = Stage::Check;
            current.round["outcome"] = outcome.into();
            record.past.push(current.round.clone());
            store.save(record)?;
        }
    }
    // The record already holds the outcome, so an answer that stays on the board does no harm.
    if !answer.is_null() && desk.remove(number).is_err() {
        result["left_on_board"] = true.into();
    }
    Ok(result)
}

/// Compares an agreed change once more, and asks to take it back when its gain is gone.
fn check(store: &Store, record: &mut Record, limits: &Limits, desk: Desk) -> Result<Value, String> {
    let current = record.current.as_mut().ok_or("no change to check")?;
    let case = &current.case;
    let found = case::target(&case.target)
        .and_then(|now| Ok((case::replace(&now, &case.new, &case.old)?, now)));
    let Ok((back, now)) = found else {
        let outcome = "the agreed text is not in the file, so there is nothing to check";
        close(store, record, outcome)?;
        return Ok(json!({"result": outcome, "next": "case"}));
    };
    let (mut round, verdict) = compare(case, &store.case(), limits)?;
    round["check"] = true.into();
    current.round = round.clone();
    if !verdict.judged {
        round["next"] = "check".into();
        record.past.push(round.clone());
        store.save(record)?;
        return Ok(round);
    }
    if verdict.dropped.is_none() {
        round["next"] = "case".into();
        close(store, record, "the gain is still there")?;
        return Ok(round);
    }
    current.question = question::ask_back(case, &round, desk.local())?;
    current.before = hex::sha256(&now);
    current.after = hex::sha256(&back);
    current.stage = Stage::AskedBack;
    current.desk = desk;
    current.number = None;
    store.save(record)?;
    asked(store, record, round)
}

fn asked(store: &Store, record: &mut Record, mut round: Value) -> Result<Value, String> {
    post(store, record)?;
    if let Some(current) = &record.current {
        round["question"] = json!(current.number);
        round["url"] = json!(current.url);
        round["next"] = "wait".into();
    }
    Ok(round)
}

fn round(dir: Option<&str>, m: &ArgMatches) -> Result<Value, String> {
    let flag = |name: &str| m.get_one::<String>(name).map(String::as_str);
    let run = flag("run").ok_or("missing --run, the Orca Run that gets the answer")?;
    let (home, limits) = enabled()?;
    let store = Store::new(&home, true)?;
    let mut record = store.load()?;
    let state = settle(&store, &mut record)?;
    match (state["next"].as_str(), dir) {
        (Some("wait" | "later"), _) => return Ok(state),
        (Some("check"), None) => {
            let desk = Desk::open(run, flag("config"))?;
            return check(&store, &mut record, &limits, desk);
        }
        (Some("check"), Some(_)) => {
            return Err("an agreed change waits for its second comparison. Run `ikarus improve run` without a case folder".into());
        }
        (_, None) => return Err("no change waits for a comparison, so name a case folder".into()),
        _ => (),
    }
    let dir = Path::new(dir.unwrap_or_default());
    let case = Case::open(dir)?;
    let lines = case.lines(dir)?;
    if lines.is_subset(&record.seen) {
        return Err(
            "this evidence already had its trial. A new one needs a quote that no trial used"
                .into(),
        );
    }
    let desk = Desk::open(run, flag("config"))?;
    // A question that does not fit must not cost a trial.
    question::ask(&case, &Value::Null, desk.local())?;
    let (mut round, verdict) = compare(&case, dir, &limits)?;
    if verdict.judged && verdict.shown {
        record.seen.extend(lines);
    }
    if verdict.dropped.is_some() {
        record.past.push(round.clone());
        store.save(&mut record)?;
        round["next"] = "case".into();
        return Ok(round);
    }
    // The file can have changed since the check before the runs.
    let (before, after) = case.change().map_err(|e| format!("after the runs: {e}"))?;
    round["bytes"] = json!({"old": before.len(), "new": after.len()});
    store.keep(&case, dir)?;
    record.current = Some(Current {
        stage: Stage::Asked,
        question: question::ask(&case, &round, desk.local())?,
        case,
        desk,
        number: None,
        url: None,
        before: hex::sha256(&before),
        after: hex::sha256(&after),
        round: round.clone(),
    });
    store.save(&mut record)?;
    asked(&store, &mut record, round)
}

fn status() -> Result<Value, String> {
    let home = home()?;
    let file = settings(&home)?;
    let limits = limits(&file)?;
    let record = Store::new(&home, false)?.load()?;
    Ok(json!({
        "enabled": limits.enabled,
        "max_tokens": limits.max_tokens,
        "max_minutes": limits.max_minutes,
        "settings": file,
        "open": record.current.map(|c| json!({
            "stage": c.stage,
            "problem": c.case.problem,
            "file": c.case.target,
            "question": c.number,
            "url": c.url,
        })),
        "past": record.past,
    }))
}

pub(crate) fn run(command: &str, args: &[&str], m: &ArgMatches) -> Result<Value, String> {
    match (command, args) {
        ("run", [] | [_]) => round(args.first().copied(), m),
        ("settle", []) => {
            let (home, _) = enabled()?;
            let store = Store::new(&home, true)?;
            let mut record = store.load()?;
            settle(&store, &mut record)
        }
        ("status", []) => status(),
        ("suite", [dir]) => {
            let flag = |name: &str| m.get_one::<String>(name).map(String::as_str);
            let setup = flag("setup").ok_or("missing --setup, the folder with the texts to test")?;
            let names: Vec<_> = m.get_many("case").into_iter().flatten().collect();
            let keep = flag("keep").map(Path::new);
            let (_, limits) = enabled()?;
            let (dir, setup) = (Path::new(dir), Path::new(setup));
            suite::run(dir, setup, &names, flag("runs"), keep, &limits)
        }
        _ => Err("usage: ikarus improve run [case folder] --run <Run>, ikarus improve settle, ikarus improve status or ikarus improve suite <folder of cases> --setup <folder>".into()),
    }
}
