use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["codex-plugin", "sync"],
        flags: &[],
    },
    Command {
        path: &["codex-plugin", "check"],
        flags: &[],
    },
];
