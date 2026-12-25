pub mod account;
pub mod api;
pub mod board;
pub mod census;
pub mod claims;
pub mod clients;
pub mod dispatch;
pub mod improve;
pub mod kickoff;
pub mod launch;
pub mod mail;
pub mod meter;
pub mod node;
pub mod plots;
pub mod redispatch;
pub mod remote;
pub mod repository;
pub mod slots;
pub mod turn_end;
pub mod usage;
pub mod worker;
pub mod workspace;

pub const COMMANDS: &[&[slop_core::Command]] = &[
    launch::COMMANDS,
    workspace::COMMANDS,
    repository::COMMANDS,
    dispatch::COMMANDS,
    clients::COMMANDS,
    plots::COMMANDS,
    kickoff::COMMANDS,
    slots::COMMANDS,
    claims::COMMANDS,
    mail::COMMANDS,
    board::COMMANDS,
    worker::COMMANDS,
    redispatch::COMMANDS,
    account::COMMANDS,
    meter::COMMANDS,
    usage::COMMANDS,
    census::COMMANDS,
    improve::COMMANDS,
    node::COMMANDS,
    turn_end::COMMANDS,
];
