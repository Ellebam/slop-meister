use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["check"],
    flags: &[
        ("kind", 1),
        ("skip", 1),
        ("report", 1),
        ("list", 0),
        ("inventory", 0),
    ],
}];
