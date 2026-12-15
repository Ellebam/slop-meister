pub mod action;
pub mod approval;
pub mod env;
pub mod metadata;
pub mod op;
pub mod tier;

pub const COMMANDS: &[&[slop_core::Command]] = &[
    op::COMMANDS,
    metadata::COMMANDS,
    action::read::COMMANDS,
    action::write::COMMANDS,
];
