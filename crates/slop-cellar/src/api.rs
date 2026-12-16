use slop_core::api::{Unavailable, doctor::Check, units::Unit};
use std::path::Path;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub struct Lease {
    _lock: slop_core::api::lock::Lock,
}

pub fn acquire(_root: &Path) -> Result<Lease, Unavailable> {
    Err(Unavailable)
}
