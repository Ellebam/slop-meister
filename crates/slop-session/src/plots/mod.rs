use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["plots", "list"],
        flags: &[],
    },
    Command {
        path: &["plots", "show"],
        flags: &[("tasks", 0), ("commit", 0), ("shipping", 0), ("slots", 0)],
    },
    Command {
        path: &["plots", "declare"],
        flags: &[],
    },
];
