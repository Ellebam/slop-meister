use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["action", "jira-read"],
        flags: &[],
    },
    Command {
        path: &["action", "confluence-read"],
        flags: &[],
    },
    Command {
        path: &["action", "asc-read"],
        flags: &[],
    },
];
