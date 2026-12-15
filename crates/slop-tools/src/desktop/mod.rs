use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["desktop", "start"],
        flags: &[],
    },
    Command {
        path: &["desktop", "status"],
        flags: &[],
    },
    Command {
        path: &["desktop", "handover"],
        flags: &[],
    },
    Command {
        path: &["desktop", "takeover"],
        flags: &[],
    },
    Command {
        path: &["desktop", "shot"],
        flags: &[],
    },
    Command {
        path: &["desktop", "launch"],
        flags: &[],
    },
    Command {
        path: &["desktop", "ready"],
        flags: &[],
    },
    Command {
        path: &["desktop", "stop"],
        flags: &[],
    },
    Command {
        path: &["desktop", "crop"],
        flags: &[],
    },
    Command {
        path: &["desktop", "click"],
        flags: &[],
    },
    Command {
        path: &["desktop", "scroll"],
        flags: &[],
    },
    Command {
        path: &["desktop", "key"],
        flags: &[],
    },
    Command {
        path: &["desktop", "text"],
        flags: &[],
    },
    Command {
        path: &["desktop", "url"],
        flags: &[],
    },
    Command {
        path: &["desktop", "clip"],
        flags: &[],
    },
];
