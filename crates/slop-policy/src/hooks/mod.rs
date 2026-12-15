use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["hook", "guard"],
        flags: &[],
    },
    Command {
        path: &["hook", "agy-guard"],
        flags: &[],
    },
    Command {
        path: &["hook", "notice"],
        flags: &[],
    },
    Command {
        path: &["hook", "state"],
        flags: &[],
    },
];
