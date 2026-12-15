use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["prompt", "show"],
        flags: &[],
    },
    Command {
        path: &["prompt", "answer"],
        flags: &[],
    },
];
