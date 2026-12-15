use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["slot", "up"],
        flags: &[("slot", 1), ("host", 1)],
    },
    Command {
        path: &["slot", "down"],
        flags: &[("slot", 1), ("force", 0), ("host", 1)],
    },
    Command {
        path: &["slot", "status"],
        flags: &[("host", 1)],
    },
];
