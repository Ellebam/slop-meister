use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["serve", "board"],
    flags: &[("local", 0)],
}];
