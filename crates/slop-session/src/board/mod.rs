use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["board", "start"],
        flags: &[],
    },
    Command {
        path: &["board", "stop"],
        flags: &[],
    },
    Command {
        path: &["board", "status"],
        flags: &[],
    },
    Command {
        path: &["board", "post"],
        flags: &[],
    },
    Command {
        path: &["board", "pickup"],
        flags: &[],
    },
    Command {
        path: &["board", "withdraw"],
        flags: &[],
    },
    Command {
        path: &["board", "list"],
        flags: &[],
    },
];
