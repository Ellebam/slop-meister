pub use crate::{Asset, WEB};
use slop_core::api::{
    Unavailable,
    boardwire::{AgentReply, AgentRequest},
    doctor::Check,
    units::{ServerRole, Unit},
};
use slop_transcripts::api::Batch;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
use slop_core::api::{
    hosts::Part,
    units::{Account, Schedule},
};
pub const UNITS: &[Unit] = &[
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
        ServerRole::Ikarus => return Err(Unavailable),
    }
    .map_err(|_| Unavailable)
}

pub fn board(request: &AgentRequest) -> Result<AgentReply, Unavailable> {
    let path = std::env::var_os("SLOP_BOARD_CONFIG").ok_or(Unavailable)?;
    let config = crate::board::settings(path.as_ref()).map_err(|_| Unavailable)?;
    let value = serde_json::to_value(request).map_err(|_| Unavailable)?;
    let reply = crate::board::call(&config, &value).map_err(|_| Unavailable)?;
    serde_json::from_value(reply).map_err(|_| Unavailable)
}

pub fn collect(_node: &str, _batch: &Batch) -> Result<(), Unavailable> {
    Err(Unavailable)
}

pub fn run(command: &[&str], matches: &clap::ArgMatches) -> Option<std::process::ExitCode> {
    let result = match command {
        ["serve", "board"] => {
            crate::board::start(matches.get_one("config"), matches.get_flag("local"))
        }
        ["serve", "grove"] => {
            crate::grove::start(matches.get_one("config"), matches.get_one("port"))
        }
        ["serve", "board-notify"] => crate::notify::start(matches),
        ["serve", "board-request"] => crate::board::request(matches),
        _ => return None,
    };
    Some(match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("Service failed. Check settings, storage and sockets.");
            std::process::ExitCode::FAILURE
        }
    })
}
