use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["mail", "send"],
        flags: &[],
    },
    Command {
        path: &["mail", "bot-reply"],
        flags: &[],
    },
    Command {
        path: &["mail", "bot-ask-board"],
        flags: &[],
    },
    Command {
        path: &["mail", "bot-clear-push"],
        flags: &[],
    },
];
