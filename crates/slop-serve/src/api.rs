pub use crate::{Asset, WEB};
use slop_core::api::{
    Unavailable,
    boardwire::{AgentReply, AgentRequest},
    doctor::Check,
    units::{ServerRole, Unit},
};
use slop_transcripts::api::Batch;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub fn serve(_role: ServerRole) -> Result<(), Unavailable> {
    Err(Unavailable)
}

pub fn board(_request: &AgentRequest) -> Result<AgentReply, Unavailable> {
    Err(Unavailable)
}

pub fn collect(_node: &str, _batch: &Batch) -> Result<(), Unavailable> {
    Err(Unavailable)
}
