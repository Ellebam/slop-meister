use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["review", "run"],
        flags: &[
            ("direction", 1),
            ("mode", 1),
            ("cwd", 1),
            ("prompt", 1),
            ("prompt-file", 1),
            ("guide", 1),
            ("effort", 1),
            ("model", 1),
        ],
    },
    Command {
        path: &["review", "replace"],
        flags: &[("mode", 1), ("board-answer", 1)],
    },
];
