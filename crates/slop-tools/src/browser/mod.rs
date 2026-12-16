use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["browser", "start"],
        flags: &[("profile", 1), ("private-display", 0)],
    },
    Command {
        path: &["browser", "run"],
        flags: &[],
    },
    Command {
        path: &["browser", "check"],
        flags: &[("step", 1)],
    },
    Command {
        path: &["browser", "fill"],
        flags: &[("step", 1)],
    },
    Command {
        path: &["browser", "close"],
        flags: &[],
    },
];
