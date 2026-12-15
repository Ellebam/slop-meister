use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["worker", "status"],
        flags: &[("environment", 1), ("host", 1)],
    },
    Command {
        path: &["worker", "watch"],
        flags: &[("run", 1), ("member", 1)],
    },
    Command {
        path: &["worker", "activity"],
        flags: &[],
    },
    Command {
        path: &["worker", "watch-ensure"],
        flags: &[],
    },
    Command {
        path: &["worker", "timer"],
        flags: &[],
    },
];
