use slop_core::api::{Unavailable, doctor::Check, units::Unit};
use std::ffi::OsString;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

pub fn wrapped_command(_argv: &[OsString]) -> Decision {
    Decision::Deny
}

pub enum Client {
    Claude,
    Codex,
    Agy,
    OpenCode,
}

pub fn render(_client: Client, _source: &str) -> Result<Vec<u8>, Unavailable> {
    Err(Unavailable)
}
