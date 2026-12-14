use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["review", "council"],
    flags: &[
        ("prompt-file", 1),
        ("dir", 1),
        ("round", 1),
        ("skip", 1),
        ("advanced", 0),
    ],
}];
