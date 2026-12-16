use slop_core::api::{Unavailable, doctor::Check, units::Unit};
use std::path::Path;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub struct Profile {
    pub model: String,
    pub effort: String,
}

pub fn resolve(_plot: &Path, _stage: &str) -> Result<Profile, Unavailable> {
    Err(Unavailable)
}
