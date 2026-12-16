use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["op", "run"],
        flags: &[("env-file", 1)],
    },
    Command {
        path: &["op", "tier-two"],
        flags: &[("reason", 1)],
    },
    Command {
        path: &["op", "desktop"],
        flags: &[],
    },
];
