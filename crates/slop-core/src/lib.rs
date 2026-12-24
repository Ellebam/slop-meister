pub mod api;
pub mod boardwire;
pub mod config;
pub mod doctor;
pub mod envelope;
pub mod hex;
pub mod hosts;
pub mod ledger;
pub mod lock;
pub mod names;
pub mod paths;
pub mod process;
pub mod release;
pub mod state;
pub mod units;
pub mod validate;

pub struct Command {
    pub path: &'static [&'static str],
    pub flags: &'static [(&'static str, usize)],
}
