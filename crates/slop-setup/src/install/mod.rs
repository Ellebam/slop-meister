use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["install"],
        flags: &[("all", 0), ("diff", 0)],
    },
    Command {
        path: &["install", "drift"],
        flags: &[],
    },
    Command {
        path: &["install", "clean"],
        flags: &[("apply", 0)],
    },
];
