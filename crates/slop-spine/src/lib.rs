pub mod api;
pub mod bench;
pub mod candidate;
pub mod council;
pub mod deliver;
pub mod gate;
pub mod lock;
pub mod profile;
pub mod receipt;
pub mod resolve;
pub mod review;
pub mod ship;
pub mod stage;
pub mod timing;

pub const COMMANDS: &[&[slop_core::Command]] = &[
    resolve::COMMANDS,
    timing::COMMANDS,
    review::COMMANDS,
    candidate::COMMANDS,
    council::COMMANDS,
    deliver::COMMANDS,
    gate::COMMANDS,
    bench::COMMANDS,
    receipt::COMMANDS,
];
