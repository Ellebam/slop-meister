use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["spine", "resolve"],
        flags: &[("plot", 1)],
    },
    Command {
        path: &["spine", "explain"],
        flags: &[],
    },
];
