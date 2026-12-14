use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["node", "gc"],
        flags: &[],
    },
    Command {
        path: &["node", "server-gc"],
        flags: &[],
    },
];
