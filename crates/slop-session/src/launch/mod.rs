use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["launch"],
    flags: &[
        ("directory", 0),
        ("tool", 1),
        ("model", 1),
        ("kind", 1),
        ("tier", 2),
        ("profile", 1),
        ("set", 1),
        ("issue", 1),
        ("repository", 1),
        ("push-branch", 2),
        ("managed-by", 1),
        ("proof-for", 1),
        ("host", 1),
        ("redispatch", 0),
        ("reload", 0),
        ("confirm", 0),
        ("confirm-timeout", 1),
        ("abandon", 0),
        ("handoff", 1),
        ("note", 1),
        ("resume", 1),
        ("preflight", 0),
    ],
}];
