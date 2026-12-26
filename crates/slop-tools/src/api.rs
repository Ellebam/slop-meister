use slop_core::api::{Unavailable, doctor::Check, units::Unit};

pub use crate::{COMMANDS, bloom::build::BLOCKS};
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
    use std::process::ExitCode;
    let result = match command {
        ["browser", action] => return Some(crate::browser::run(action, matches)),
        ["desktop", action] => return Some(crate::desktop::run(action, matches)),
        ["authenticator", action] => return Some(crate::authenticator::run(action, matches)),
        ["codex-plugin", action @ ("sync" | "check")] => {
            crate::codex_plugin::run(*action == "sync")
        }
        ["ci", "rerun"] => {
            return Some(match crate::ci::run(matches) {
                Ok(crate::ci::Outcome::Passed) => ExitCode::SUCCESS,
                Ok(crate::ci::Outcome::Failed) => ExitCode::FAILURE,
                // Neither passed nor 75, which other commands use for try again.
                Ok(crate::ci::Outcome::Queued) => ExitCode::from(3),
                Err(e) => {
                    eprintln!("CI RERUN BLOCKED: {e}");
                    ExitCode::FAILURE
                }
            });
        }
        ["ci", "watch"] => {
            return Some(match crate::ci::watch::run(matches) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(e) => {
                    eprintln!("the watch cannot work: {e}");
                    ExitCode::FAILURE
                }
            });
        }
        ["hologram", "build"] => {
            return Some(match crate::bloom::build::run(matches) {
                Ok(()) => ExitCode::SUCCESS,
                Err((code, message)) => {
                    eprintln!("{message}");
                    ExitCode::from(code)
                }
            });
        }
        ["hologram", "shots"] => crate::bloom::shots::run(matches),
        _ => return grove(command, matches),
    };
    Some(match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    })
}

fn grove(command: &[&str], matches: &clap::ArgMatches) -> Option<std::process::ExitCode> {
    use crate::bloom::{cleanup, publish, receive};
    use std::{path::Path, process::ExitCode};
    let ["hologram", op @ ("receive" | "cleanup" | "publish")] = command else {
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
            eprintln!("Holodeck refused the source, settings or storage.");
            ExitCode::FAILURE
        }
    })
}
