use crate::paths::Paths;

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Healthy,
    Disabled,
    Problem(&'static str),
}

pub struct Check {
    pub name: &'static str,
    pub run: fn(&Paths) -> Status,
}
