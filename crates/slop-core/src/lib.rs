pub mod api;
pub mod boardwire;
pub mod config;
pub mod doctor;
pub mod envelope;
pub mod hosts;
pub mod lock;
pub mod paths;
pub mod process;
pub mod release;
pub mod state;
pub mod units;

pub struct Command {
    pub path: &'static [&'static str],
    pub flags: &'static [(&'static str, usize)],
}
