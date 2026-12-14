use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["config", "show"],
        flags: &[],
    },
    Command {
        path: &["config", "check"],
        flags: &[],
    },
];
