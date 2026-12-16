use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["dispatch"],
    flags: &[("open", 0), ("host-name", 1), ("model", 1)],
}];
