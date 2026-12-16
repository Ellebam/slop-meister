use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["ci", "rerun"],
    flags: &[("run", 1), ("cwd", 1), ("status", 0)],
}];
