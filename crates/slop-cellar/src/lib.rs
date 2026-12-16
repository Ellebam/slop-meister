pub mod adopt;
pub mod api;
pub mod bundle;
pub mod commit;
pub mod drive;
pub mod lease;
pub mod lint;
pub mod obsidian;
pub mod questions;
pub mod repo;
pub mod sweep;
pub mod sync;
pub mod todos;

pub const COMMANDS: &[&[slop_core::Command]] = &[
    lease::COMMANDS,
    repo::COMMANDS,
    commit::COMMANDS,
    adopt::COMMANDS,
    lint::COMMANDS,
    sweep::COMMANDS,
    sync::COMMANDS,
    drive::COMMANDS,
    todos::COMMANDS,
    questions::COMMANDS,
    obsidian::COMMANDS,
];
