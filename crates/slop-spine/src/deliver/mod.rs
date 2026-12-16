use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["deliver"],
    flags: &[
        ("cwd", 1),
        ("push-only", 0),
        ("tag", 1),
        ("title", 1),
        ("body-file", 1),
        ("review-in-notes", 0),
    ],
}];
