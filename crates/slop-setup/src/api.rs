use slop_core::api::{
    Unavailable,
    doctor::{Check, Status},
    paths::Paths,
    units::Unit,
};
use slop_policy::api::Client;
use slop_spine::api::Profile;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub fn render(_client: Client, _profile: &Profile) -> Result<Vec<u8>, Unavailable> {
    Err(Unavailable)
}

pub fn doctor(_paths: &Paths, _checks: &[&[Check]]) -> Result<Vec<Status>, Unavailable> {
    Err(Unavailable)
}

pub fn units(_paths: &Paths, _declarations: &[&[Unit]]) -> Result<(), Unavailable> {
    Err(Unavailable)
}
