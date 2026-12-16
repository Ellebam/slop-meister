use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["update"],
    flags: &[("to", 1), ("rollback", 0)],
}];
