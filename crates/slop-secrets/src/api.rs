use slop_core::api::{Unavailable, doctor::Check, units::Unit};
use slop_policy::api::{self, Decision};
use std::ffi::OsString;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub fn run(_action: &str, argv: &[OsString]) -> Result<u8, Unavailable> {
    if api::wrapped_command(argv) != Decision::Allow {
        return Err(Unavailable);
    }
    Err(Unavailable)
}
