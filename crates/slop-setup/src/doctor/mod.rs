use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["doctor"],
    flags: &[("cellar", 1)],
}];
