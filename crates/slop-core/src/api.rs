pub use crate::{
    Command, boardwire, config, doctor, envelope, hex, hosts, lock, paths, process, release, state,
    units, validate,
};

#[derive(Debug, PartialEq, Eq)]
pub struct Unavailable;
