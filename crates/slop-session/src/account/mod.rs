use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["account", "status"],
        flags: &[],
    },
    Command {
        path: &["account", "stop"],
        flags: &[],
    },
];
