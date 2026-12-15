use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["node", "units"],
    flags: &[("check", 0)],
}];
