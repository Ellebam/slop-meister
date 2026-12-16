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
        "plan" | "plan_review" | "security" | "support" => "support",
        "diff" | "end_review" | "end_reviewer" => "end_reviewer",
        "worker" | "implement" => "worker",
        _ => return Err(Unavailable),
    };
    let choice = resolved.roles.get(role).ok_or(Unavailable)?;
    Ok(Profile {
        model: choice.model.clone(),
        effort: choice.effort.clone(),
    })
}

use clap::ArgMatches;
use serde_json::{Value, json};
use std::process::ExitCode;

pub fn run(command: &[&str], matches: &ArgMatches) -> Option<ExitCode> {
    let result = match command {
        ["spine", "resolve"] => crate::resolve::show(matches),
        ["spine", "explain" | "gate" | "bench" | "timing" | "receipt"]
        | ["review", "run" | "replace" | "council"]
        | ["candidate", "freeze" | "status" | "verify-commit"]
        | ["deliver"] => session_command(command, matches),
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

fn session_command(command: &[&str], args: &ArgMatches) -> crate::Result<Value> {
    use crate::{arg, candidate, lock::Session};
    let repo = Path::new(arg(args, "cwd").unwrap_or("."));
    let s = Session::open(repo)?;
    match command {
        ["spine", "explain"] => Ok(json!(s.settings)),
        ["spine", "timing"] => crate::timing::report(&s, args),
        ["spine", "gate"] => crate::gate::run(&s),
        ["spine", "bench"] => crate::bench::run(&s),
        ["spine", "receipt"] => {
            let mut list = args
                .get_many::<std::ffi::OsString>("operands")
                .into_iter()
                .flatten();
            let kind = list
                .next()
                .and_then(|v| v.to_str())
                .ok_or("missing receipt type")?;
            if list.next().is_some() {
                return Err("unexpected receipt argument".into());
            }
            crate::receipt::accept(&s, kind, arg(args, "run").ok_or("missing --run")?)
        }
        ["review", "council"] => crate::council::run(&s, args),
        ["review", action] => crate::review::run(&s, args, *action == "replace"),
        ["candidate", "freeze"] => Ok(json!(candidate::freeze(&s)?)),
        ["candidate", "status"] => Ok(json!(candidate::current(&s)?)),
        ["candidate", "verify-commit"] => Ok(json!(candidate::verify(
            &s,
            arg(args, "commit").ok_or("missing commit")?
        )?)),
        ["deliver"] => crate::deliver::run(&s, args),
        _ => Err("unknown command".into()),
    }
}
