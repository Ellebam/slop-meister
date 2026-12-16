use slop_core::api::{Unavailable, doctor::Check, units::Unit};
use std::path::Path;

pub const COMMANDS: &[&[slop_core::api::Command]] = &[];
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
}

pub struct Batch {
    pub cursor: Vec<u8>,
    pub usage: Usage,
    pub truncated: bool,
}

pub fn read(_store: &Path, _cursor: &[u8], _byte_budget: usize) -> Result<Batch, Unavailable> {
    crate::reader::read(_store, _cursor, _byte_budget)
}
pub use crate::reader::activity::{Activity, Event, Facts, activity};
