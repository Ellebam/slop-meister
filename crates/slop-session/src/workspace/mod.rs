use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["workspace", "remove"],
        flags: &[("force", 0), ("self", 0), ("stop-only", 0)],
    },
    Command {
        path: &["workspace", "occupants"],
        flags: &[],
    },
    Command {
        path: &["workspace", "check"],
        flags: &[("verify-only", 0)],
    },
    Command {
        path: &["workspace", "forget"],
        flags: &[],
    },
];
