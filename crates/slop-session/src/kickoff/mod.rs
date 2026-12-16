use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["kickoff", "check"],
        flags: &[],
    },
    Command {
        path: &["kickoff", "rules"],
        flags: &[],
    },
];
