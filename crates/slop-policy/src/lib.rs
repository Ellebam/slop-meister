pub mod api;
pub mod hooks;
pub mod prompt;
pub mod render;
pub mod rules;

pub const COMMANDS: &[&[slop_core::Command]] = &[hooks::COMMANDS, prompt::COMMANDS];
