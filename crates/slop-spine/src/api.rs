use slop_core::api::{Unavailable, doctor::Check, units::Unit};
use std::path::Path;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub struct Profile {
    pub model: String,
    pub effort: String,
}

pub fn resolve(plot: &Path, stage: &str) -> Result<Profile, Unavailable> {
    let name = plot
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or(Unavailable)?;
    let resolved =
        crate::profile::load(crate::profile::Request::new(name)).map_err(|_| Unavailable)?;
    let role = match stage {
        "plan" | "plan_review" | "security" | "support" | "diff" => "support",
        "end_review" | "end_reviewer" => "end_reviewer",
        "worker" | "implement" => "worker",
        _ => return Err(Unavailable),
    };
    let choice = resolved.roles.get(role).ok_or(Unavailable)?;
    Ok(Profile {
        model: choice.model.clone(),
        effort: choice.effort.clone(),
    })
}

/// The model and effort that a worker of this tool starts with.
pub fn worker(tool: &str) -> crate::Result<Profile> {
    let mut request = crate::profile::Request::new("default");
    request.worker = tool;
    let resolved = crate::profile::load(request)?;
    let choice = resolved.roles.get("worker").ok_or("no worker model")?;
    Ok(Profile {
        model: choice.model.clone(),
        effort: choice.effort.clone(),
    })
}

use crate::review::members::Group;
use clap::ArgMatches;
use serde_json::{Value, json};
use std::process::ExitCode;

pub fn run(
    command: &[&str],
    matches: &ArgMatches,
    submit: fn(&ArgMatches) -> crate::Result<Value>,
    ask: crate::review::Ask,
) -> Option<ExitCode> {
    let result = match command {
        ["spine", "receipt"]
            if ["candidate", "verdict", "evidence-file"]
                .iter()
                .any(|k| crate::arg(matches, k).is_some()) =>
        {
            submit(matches)
        }
        ["spine", "resolve"] => crate::resolve::show(matches),
        ["spine", "explain" | "gate" | "bench" | "timing" | "receipt"]
        | ["review", "run" | "council"]
        | ["candidate", "freeze" | "status" | "verify-commit"]
        | ["deliver"] => session_command(command, matches, ask),
        _ => return None,
    };
    let code = u8::from(result.is_err());
    if matches.get_flag("json") {
        let reply = match result {
            Ok(value) => json!({"v":1,"ok":true,"exit_code":0,"result":value}),
            Err(reason) => json!({"v":1,"ok":false,"exit_code":code,"error":reason}),
        };
        println!("{reply}");
    } else {
        match result {
            Ok(Value::String(text)) => println!("{text}"),
            Ok(value) => println!("{value:#}"),
            Err(reason) => eprintln!("{reason}"),
        }
    }
    Some(ExitCode::from(code))
}

fn session_command(
    command: &[&str],
    args: &ArgMatches,
    ask: crate::review::Ask,
) -> crate::Result<Value> {
    use crate::{arg, candidate, lock::Session};
    let repo = Path::new(arg(args, "cwd").unwrap_or("."));
    let open = match command {
        ["spine", "explain" | "timing"] | ["candidate", "status" | "verify-commit"] => {
            Session::reading
        }
        _ => Session::local,
    };
    let s = open(repo).map_err(|error| {
        if command == ["spine", "explain"] && error == "missing session state" {
            format!("{error}. Run ikarus spine explain in a session worktree. Before launch, use ikarus spine resolve --plot <plot> --tool <tool> --json.")
        } else {
            error
        }
    })?;
    match command {
        ["spine", "explain"] => {
            let mut info = json!(s.settings);
            info["proof_runs"] = json!(s.launch.proof_runs);
            info["repins"] = json!(s.launch.repins);
            info["shipping"] = json!(s.launch.shipping);
            info["shipping_order"] = json!(s.launch.shipping_order);
            Ok(info)
        }
        ["spine", "timing"] => crate::timing::report(&s, args),
        ["spine", "gate"] => crate::gate::run(&s),
        ["spine", "bench"] => crate::bench::run(&s),
        ["spine", "receipt"] => crate::receipt::accept(&s, args),
        ["review", "council"] => crate::council::run(&s, args),
        ["review", "run"] => crate::review::run(&Group::open(s)?, args, ask),
        ["candidate", "freeze"] => Ok(json!(candidate::freeze(&s)?)),
        ["candidate", "status"] => Ok(json!(candidate::current(&s)?)),
        ["candidate", "verify-commit"] => Ok(json!(candidate::verify(
            &s,
            arg(args, "commit").ok_or("missing commit")?
        )?)),
        ["deliver"] => crate::deliver::run(&Group::open(s)?, args, ask),
        _ => Err("unknown command".into()),
    }
}
