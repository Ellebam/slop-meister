use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["redispatch", "inspect"],
        flags: &[],
    },
    Command {
        path: &["redispatch", "verify"],
        flags: &[],
    },
    Command {
        path: &["redispatch", "stall"],
        flags: &[],
    },
    Command {
        path: &["redispatch", "bot"],
        flags: &[],
    },
];
