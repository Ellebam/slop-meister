mod remote;

use clap::{Arg, ArgAction, Command};
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

fn add(
    parent: &mut Command,
    path: &'static [&'static str],
    flags: &'static [(&'static str, usize)],
) {
    let name = path[0];
    if parent.find_subcommand(name).is_none() {
        let next = std::mem::take(parent).subcommand(Command::new(name).subcommand_required(true));
        *parent = next;
    }
    let node = parent.find_subcommand_mut(name).unwrap();
    if path.len() > 1 {
        return add(node, &path[1..], flags);
    }
    let mut command = std::mem::take(node)
        .subcommand_required(false)
        .about("Unavailable in this build (exit 78)")
        .arg(
            Arg::new("operands")
                .num_args(0..)
                .value_parser(clap::value_parser!(OsString)),
        );
    for &(flag, arity) in flags {
        let action = if arity == 0 {
            ArgAction::SetTrue
        } else {
            ArgAction::Append
        };
        command = command.arg(Arg::new(flag).long(flag).action(action).num_args(arity));
    }
    *node = command;
}

fn cli() -> Command {
    let mut root = Command::new("slop")
        .version(env!("CARGO_PKG_VERSION"))
        .subcommand_required(true)
        .arg(
            Arg::new("json")
                .long("json")
                .global(true)
                .action(ArgAction::SetTrue),
        );
    for groups in [
        slop_session::COMMANDS,
        slop_spine::COMMANDS,
        slop_policy::COMMANDS,
        slop_secrets::COMMANDS,
        slop_cellar::COMMANDS,
        slop_setup::COMMANDS,
        slop_serve::COMMANDS,
        slop_tools::COMMANDS,
    ] {
        for &group in groups {
            for command in group {
                add(&mut root, command.path, command.flags);
            }
        }
    }
    root.subcommand(Command::new("remote-stdio").about("Read one JSON request from standard input"))
}

fn main() -> ExitCode {
    let mut args: Vec<_> = std::env::args_os().collect();
    let alias = match Path::new(&args[0]).file_name().and_then(|s| s.to_str()) {
        Some("op") => Some("op"),
        Some("slop-cellar" | "slopmeister-vault") => Some("cellar"),
        Some("slop-prompt" | "slopmeister-prompt") => Some(
            if matches!(
                args.get(1).and_then(|s| s.to_str()),
                Some("show" | "answer")
            ) {
                "prompt"
            } else {
                "hook"
            },
        ),
        Some("decision-board" | "grove") => return ExitCode::from(78),
        _ => None,
    };
    if let Some(name) = alias {
        args.insert(1, name.into());
    }
    let parsed = cli().get_matches_from(args);
    let mut matches = &parsed;
    let mut path = Vec::new();
    while let Some((name, child)) = matches.subcommand() {
        path.push(name);
        matches = child;
    }
    if path == ["remote-stdio"] {
        return remote::dispatch();
    }
    if path[0] == "serve" {
        std::hint::black_box(slop_serve::WEB);
    }
    let name = path.join(" ");
    let raw = matches!(path[0], "hook" | "op" | "receive" | "collect") || name == "cellar obsidian";
    if parsed.get_flag("json") && !raw {
        println!(
            "{}",
            serde_json::json!({"v":1,"ok":false,"exit_code":78,"error":"unavailable","command":name})
        );
    } else {
        eprintln!("slop {name} is unavailable in this build");
    }
    ExitCode::from(78)
}

#[test]
fn command_tree_is_consistent() {
    cli().debug_assert();
}
