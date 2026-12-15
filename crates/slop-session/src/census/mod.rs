use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["meter", "census"],
    flags: &[("since", 1), ("until", 1)],
}];
