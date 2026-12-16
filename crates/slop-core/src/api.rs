pub use crate::{
    Command, boardwire, config, doctor, envelope, hosts, lock, paths, process, release, state,
    units,
};

#[derive(Debug, PartialEq, Eq)]
pub struct Unavailable;
