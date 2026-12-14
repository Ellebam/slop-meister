use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["spine", "timing"],
    flags: &[("since", 1), ("table", 0), ("live", 0)],
}];
