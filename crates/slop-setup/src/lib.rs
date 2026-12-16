pub mod api;
pub mod check;
pub mod config;
pub mod doctor;
pub mod gc;
pub mod install;
pub mod onboard;
pub mod quality;
pub mod render;
pub mod units;
pub mod update;

pub const COMMANDS: &[&[slop_core::Command]] = &[
    render::COMMANDS,
    quality::COMMANDS,
    check::COMMANDS,
    install::COMMANDS,
    doctor::COMMANDS,
    onboard::COMMANDS,
    config::COMMANDS,
    update::COMMANDS,
    units::COMMANDS,
    gc::COMMANDS,
];
