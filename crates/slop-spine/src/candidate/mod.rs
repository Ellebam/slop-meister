use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["candidate", "freeze"],
        flags: &[("cwd", 1)],
    },
    Command {
        path: &["candidate", "status"],
        flags: &[("cwd", 1)],
    },
    Command {
        path: &["candidate", "verify-commit"],
        flags: &[("commit", 1), ("cwd", 1)],
    },
];
