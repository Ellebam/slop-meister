use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["opencode", "start"],
    flags: &[("restore", 0)],
}];
