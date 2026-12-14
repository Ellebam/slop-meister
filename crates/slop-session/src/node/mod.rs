use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["node", "status"],
        flags: &[("host", 1)],
    },
    Command {
        path: &["node", "drain"],
        flags: &[("host", 1)],
    },
    Command {
        path: &["node", "takeover"],
        flags: &[("plot", 1), ("from", 1), ("attested", 1)],
    },
    Command {
        path: &["node", "handback"],
        flags: &[("plot", 1)],
    },
];
