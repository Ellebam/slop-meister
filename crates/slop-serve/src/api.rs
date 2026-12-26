pub use crate::{Asset, WEB};
use slop_core::api::{
    Unavailable,
    boardwire::{AgentReply, AgentRequest},
    doctor::Check,
    units::{ServerRole, Unit},
};
use slop_transcripts::api::Batch;
use std::{ffi::OsStr, path::Path};

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
use slop_core::api::{
    hosts::Part,
    units::{Account, Schedule},
};
pub const UNITS: &[Unit] = &[
    Unit {
        name: "slop-serve-ikarus",
        args: &["serve", "ikarus"],
        part: Part::Ikarus,
        feature: "serve",
        account: Account::Server(ServerRole::Ikarus),
        schedule: Schedule::Continuous,
    },
    Unit {
        name: "slop-collect",
        args: &["collect", "--continuous"],
        part: Part::Ikarus,
        feature: "serve",
        account: Account::Agent,
        schedule: Schedule::Continuous,
    },
    Unit {
        name: "slop-serve-board",
        args: &["serve", "board"],
        part: Part::Board,
        feature: "serve",
        account: Account::Server(ServerRole::Board),
        schedule: Schedule::Continuous,
    },
    Unit {
        name: "slop-serve-grove",
        args: &["serve", "grove"],
        part: Part::Grove,
        feature: "serve",
        account: Account::Server(ServerRole::Grove),
        schedule: Schedule::Continuous,
    },
    Unit {
        name: "slop-board-notify",
        args: &["serve", "board-notify"],
        part: Part::Board,
        feature: "serve",
        account: Account::Agent,
        schedule: Schedule::Continuous,
    },
];

pub fn serve(role: ServerRole) -> Result<(), Unavailable> {
    match role {
        ServerRole::Board => crate::board::start(None, false),
        ServerRole::Grove => crate::grove::start(None, None),
        ServerRole::Ikarus => crate::ikarus::start(None),
    }
    .map_err(|_| Unavailable)
}

fn board_config(path: Option<&OsStr>) -> &Path {
    Path::new(path.unwrap_or_else(|| crate::board::CONFIG.as_ref()))
}

pub fn board(request: &AgentRequest) -> Result<AgentReply, Unavailable> {
    let path = std::env::var_os("SLOP_BOARD_CONFIG");
    let config = crate::board::settings(board_config(path.as_deref())).map_err(|_| Unavailable)?;
    let value = serde_json::to_value(request).map_err(|_| Unavailable)?;
    let reply = crate::board::call(&config, &value).map_err(|_| Unavailable)?;
    serde_json::from_value(reply).map_err(|_| Unavailable)
}

#[test]
fn remote_board_defaults_only_without_an_override() {
    assert_eq!(board_config(None), Path::new(crate::board::CONFIG));
    for path in ["custom.json", ""] {
        assert_eq!(board_config(Some(path.as_ref())), Path::new(path));
    }
}

pub fn collect(node: &str, batch: &Batch) -> Result<(), Unavailable> {
    crate::collect::run(node, false, None, Some(batch)).map_err(|_| Unavailable)
}

pub fn run(command: &[&str], matches: &clap::ArgMatches) -> Option<std::process::ExitCode> {
    let result = match command {
        ["serve", "ikarus"] => crate::ikarus::start(matches.get_one("port")),
        ["collect"] => crate::collect::start(matches),
        ["spine-timing"] => crate::collect::timing::run(matches),
        ["receive"] => crate::receive::start(matches),
        ["serve", "board"] => {
            crate::board::start(matches.get_one("config"), matches.get_flag("local"))
        }
        ["serve", "holodeck"] | ["serve", "grove"] => {
            crate::grove::start(matches.get_one("config"), matches.get_one("port"))
        }
        ["serve", "board-notify"] => crate::notify::start(matches),
        ["serve", "board-request"] => crate::board::request(matches),
        _ => return None,
    };
    Some(match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => {
            match command {
                ["collect"] | ["spine-timing"] => eprintln!("Local collection unavailable"),
                ["receive"] => eprintln!("Snapshot refused"),
                _ => eprintln!("Service failed. Check settings, storage and sockets."),
            }
            std::process::ExitCode::FAILURE
        }
    })
}
