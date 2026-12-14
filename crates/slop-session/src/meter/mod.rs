use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["meter", "run"],
        flags: &[("dry-run", 0)],
    },
    Command {
        path: &["meter", "startup"],
        flags: &[],
    },
];
