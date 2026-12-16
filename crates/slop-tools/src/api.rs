use slop_core::api::{Unavailable, doctor::Check, units::Unit};

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[Unit {
    name: "slop-grove-cleanup",
    args: &["bloom", "cleanup"],
    part: slop_core::api::hosts::Part::Grove,
    feature: "serve",
    account: slop_core::api::units::Account::Agent,
    schedule: slop_core::api::units::Schedule::EverySeconds(3600),
}];

pub fn publish(page: &std::path::Path) -> Result<String, Unavailable> {
    let root = std::env::current_dir().map_err(|_| Unavailable)?;
    crate::bloom::publish::run(&root, page, &crate::bloom::publish::settings())
        .map_err(|_| Unavailable)
}

pub use slop_secrets::api::run as run_action;

pub fn run(command: &[&str], matches: &clap::ArgMatches) -> Option<std::process::ExitCode> {
    use crate::bloom::{cleanup, publish, receive};
    use std::{path::Path, process::ExitCode};
    let ["bloom", op @ ("receive" | "cleanup" | "publish")] = command else {
        return None;
    };
    let default = if *op == "publish" {
        publish::settings()
    } else {
        "/etc/slopmeister/grove.json".into()
    };
    let path = matches
        .get_one::<String>("config")
        .map(Path::new)
        .unwrap_or(&default);
    let attempt = || -> cleanup::Result<String> {
        if *op == "publish" {
            let arg = |k: &str| {
                matches
                    .get_one::<String>(k)
                    .map(Path::new)
                    .ok_or("missing source")
            };
            return publish::run(arg("worktree")?, arg("page")?, path);
        }
        let cfg = cleanup::config(path)?;
        if *op == "cleanup" {
            cleanup::run(&cfg)
        } else {
            receive::write(&cfg, &receive::read(std::io::stdin().lock())?)
        }
    };
    Some(match attempt() {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(e) if e.to_string() == cleanup::UNKNOWN => {
            eprintln!("{}", cleanup::UNKNOWN);
            ExitCode::from(65)
        }
        Err(_) => {
            eprintln!("Grove refused the source, settings or storage.");
            ExitCode::FAILURE
        }
    })
}
