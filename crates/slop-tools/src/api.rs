use slop_core::api::{Unavailable, doctor::Check, units::Unit};

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub fn publish(_page: &std::path::Path) -> Result<String, Unavailable> {
    Err(Unavailable)
}

pub use slop_secrets::api::run as run_action;
