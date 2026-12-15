use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["workspace", "repository", "add"],
        flags: &[("workspace", 1), ("repo", 1), ("push-branch", 2)],
    },
    Command {
        path: &["workspace", "repository", "status"],
        flags: &[("workspace", 1)],
    },
];
