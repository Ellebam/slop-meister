use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["action", "jira-write"],
        flags: &[],
    },
    Command {
        path: &["action", "confluence-write"],
        flags: &[],
    },
];
