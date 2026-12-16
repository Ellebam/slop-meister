use crate::hosts::Part;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerRole {
    Board,
    Grove,
    Ikarus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    Agent,
    Server(ServerRole),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Schedule {
    Continuous,
    EverySeconds(u32),
    Daily(&'static [u8]),
    Weekly,
}

pub struct Unit {
    pub name: &'static str,
    pub args: &'static [&'static str],
    pub part: Part,
    pub feature: &'static str,
    pub account: Account,
    pub schedule: Schedule,
}
