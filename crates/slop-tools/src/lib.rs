pub mod api;
pub mod authenticator;
pub mod bloom;
pub mod browser;
pub mod ci;
pub mod codex_plugin;
pub mod desktop;

pub const COMMANDS: &[&[slop_core::Command]] = &[
    bloom::build::COMMANDS,
    bloom::publish::COMMANDS,
    bloom::receive::COMMANDS,
    bloom::cleanup::COMMANDS,
    bloom::shots::COMMANDS,
    browser::COMMANDS,
    authenticator::COMMANDS,
    desktop::COMMANDS,
    ci::COMMANDS,
    codex_plugin::COMMANDS,
];
