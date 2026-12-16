use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["authenticator", "approve"],
        flags: &[("account", 1), ("host", 1), ("adb", 1)],
    },
    Command {
        path: &["authenticator", "code"],
        flags: &[("account", 1), ("host", 1), ("adb", 1)],
    },
];
