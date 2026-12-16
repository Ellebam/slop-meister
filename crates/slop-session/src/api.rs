use slop_cellar::api::Lease;
use slop_core::api::{
    Unavailable,
    boardwire::{AgentReply, AgentRequest},
    doctor::Check,
    units::Unit,
};
use slop_policy::api::Client;
use slop_spine::api::Profile;
use slop_transcripts::api::Usage;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub fn board(_request: &AgentRequest) -> Result<AgentReply, Unavailable> {
    Err(Unavailable)
}

pub fn launch(_client: Client, _profile: &Profile, _lease: &Lease) -> Result<String, Unavailable> {
    Err(Unavailable)
}

pub fn usage(_run: &str) -> Result<Usage, Unavailable> {
    Err(Unavailable)
}
