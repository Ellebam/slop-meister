use slop_cellar::api::Lease;
use slop_core::api::{
    Unavailable,
    boardwire::{AgentReply, AgentRequest},
    doctor::Check,
    units::Unit,
};
use slop_policy::api::Client;
use slop_spine::api::Profile;
use slop_transcripts::api::Usage;

pub use crate::{
    COMMANDS,
    clients::{bootstrap, verify_opening},
};
#[path = "launch/session/proof.rs"]
pub(crate) mod proof;
pub use crate::board::review::replace as replace_review_question;
pub use proof::submit as submit_proof;
pub const LAUNCH_FLAGS: &[(&str, usize)] = crate::launch::COMMANDS[0].flags;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub fn board(request: &AgentRequest) -> Result<AgentReply, Unavailable> {
    crate::board::board(request).map_err(|_| Unavailable)
}

pub fn launch(_client: Client, _profile: &Profile, _lease: &Lease) -> Result<String, Unavailable> {
    Err(Unavailable)
}

pub fn usage(run: &str) -> Result<Usage, Unavailable> {
    let home = crate::meter::identity::home().map_err(|_| Unavailable)?;
    crate::usage::totals(&home, None, Some(run))
        .map(|(usage, _, _)| usage)
        .map_err(|_| Unavailable)
}

use clap::ArgMatches;
use serde_json::{Value, json};
use std::process::ExitCode;

pub(crate) type ResultData = Result<(u8, Value), (u8, String)>;

pub type Renderer = fn(
    &slop_core::api::paths::Paths,
    &slop_core::api::release::Digest,
) -> std::io::Result<std::path::PathBuf>;
pub fn run(path: &[&str], matches: &ArgMatches, render: Renderer) -> Option<ExitCode> {
    if !COMMANDS
        .iter()
        .flat_map(|group| group.iter())
        .any(|entry| entry.path == path)
    {
        return None;
    }
    let args = matches
        .get_many::<std::ffi::OsString>("operands")
        .into_iter()
        .flatten()
        .map(|s| s.to_str())
        .collect::<Option<Vec<_>>>();
    let Some(args) = args else {
        eprintln!("expected UTF-8 session arguments");
        return Some(ExitCode::from(2));
    };
    let result = match path {
        ["node", command] if args.is_empty() => crate::node::run(command, matches)
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["account", "status"] if args.is_empty() => crate::account::sessions()
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["account", "stop"] if args.is_empty() => {
            return Some(match crate::account::stop() {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            });
        }
        ["meter", "run"] if args.is_empty() => crate::meter::run(matches.get_flag("dry-run"))
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["redispatch", command] if args.is_empty() => crate::redispatch::run(command, matches),
        ["worker", "live-starts"] => {
            crate::launch::live::run(&args, matches.get_flag("paid"), render)
                .map(|v| (0, v))
                .map_err(|e| (1, e))
        }
        ["worker", command] => crate::worker::run(command, &args, matches)
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["meter", "startup"] if args.len() == 1 => crate::usage::startup(args[0])
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["meter", "usage"] if args.is_empty() => crate::usage::run(matches)
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["meter", "census"] if args.is_empty() => crate::census::run(matches).map_err(|e| (1, e)),
        ["improve", command] => crate::improve::run(command, &args, matches)
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["hook", "turn-end"] => return Some(crate::turn_end::run()),
        ["board", command] if args.is_empty() => return Some(crate::board::run(command, matches)),
        ["mail", command] if args.is_empty() => crate::mail::run(command, matches),
        ["dispatch"] => crate::dispatch::run(&args, matches, render)
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["opencode", "start"] => crate::clients::provider::start(
            &args,
            matches.get_one::<String>("model"),
            matches.get_one::<String>("session"),
            matches.get_flag("restore"),
        )
        .map(|v| (0, v))
        .map_err(|e| (1, e)),
        ["launch"] | ["slot", "up"] => {
            crate::launch::run(&args, matches, path[0] == "slot", render)
        }
        ["slot", action @ ("status" | "down")] => crate::slots::run(action, &args, matches, render)
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["workspace", "remove"] if args.len() == 1 => {
            let ws = std::path::Path::new(args[0]);
            let force = matches.get_flag("force");
            let stop = matches.get_flag("stop-only");
            if matches.get_flag("self") {
                crate::workspace::retire(ws, force, stop)
            } else if stop {
                Err("--stop-only requires --self".into())
            } else {
                crate::workspace::remove(ws, force, None)
            }
            .map(|v| (0, v))
            .map_err(|e| (1, e))
        }
        ["workspace", "forget"] if args.len() == 1 => {
            crate::workspace::forget(std::path::Path::new(args[0]))
                .map(|v| (0, v))
                .map_err(|e| (1, e))
        }
        ["claims", command] if args.is_empty() => crate::claims::run(command, matches)
            .map(|v| (0, v))
            .map_err(|e| (1, e)),
        ["workspace", "repository", action] if args.is_empty() => {
            crate::repository::run(action, matches, render)
                .map(|v| (0, v))
                .map_err(|e| (1, e))
        }
        ["workspace", "check"] if args.len() == 1 => std::path::Path::new(args[0])
            .canonicalize()
            .map_err(|_| "missing workspace".to_string())
            .and_then(|ws| {
                if !matches.get_flag("verify-only") {
                    crate::workspace::clean(&ws)?;
                }
                crate::workspace::verify(&ws)
            })
            .map(|s| {
                (
                    0,
                    json!({"worktree":s["worktree"],"task":s["task"],"verified":true}),
                )
            })
            .map_err(|e| (1, e)),
        ["workspace", "occupants"] if args.len() == 1 => {
            crate::workspace::occupants(std::path::Path::new(args[0]))
                .map(|v| (0, v.into()))
                .map_err(|e| (1, e))
        }
        ["plots", command] => crate::plots::run(command, &args, matches, render)
            .map(|s| (0, s.into()))
            .map_err(|e| (1, e)),
        ["kickoff", command] => crate::kickoff::run(command, &args),
        _ => return None,
    };
    let code = match &result {
        Ok((code, _)) | Err((code, _)) => *code,
    };
    if matches.get_flag("json") {
        let reply = match result {
            Ok((_, value)) => json!({"v":1,"ok":code==0,"exit_code":code,"result":value}),
            Err((_, error)) => json!({"v":1,"ok":false,"exit_code":code,"error":error}),
        };
        println!("{reply}");
    } else {
        match result {
            Ok((_, Value::String(text))) => println!("{text}"),
            Ok((_, value)) => println!("{value:#}"),
            Err((_, error)) => eprintln!("{error}"),
        }
    }
    Some(ExitCode::from(code))
}

pub fn remote(
    request: &slop_core::api::envelope::Request,
    render: Renderer,
) -> Result<slop_core::api::envelope::Reply, String> {
    crate::remote::server::handle(request, render)
}
