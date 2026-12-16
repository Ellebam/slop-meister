use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["render"],
    flags: &[("check", 0)],
}];
