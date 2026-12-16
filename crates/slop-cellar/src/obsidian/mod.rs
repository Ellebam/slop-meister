use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "obsidian"],
    flags: &[],
}];

use std::{io::Write, process::Command as Child, time::Duration};
pub(crate) fn run(args: &[&str]) -> u8 {
    let Some(("--", args)) = args.split_first().map(|(a, b)| (*a, b)) else {
        return 2;
    };
    let op = args.iter().find(|a| !a.starts_with("vault=")).copied();
    if !matches!(
        op,
        Some(
            "backlinks"
                | "links"
                | "open"
                | "orphans"
                | "properties"
                | "search"
                | "tags"
                | "unresolved"
        )
    ) || args.iter().any(|a| {
        matches!(
            *a,
            "append" | "create" | "delete" | "move" | "rename" | "overwrite"
        )
    }) {
        eprintln!("refused: Obsidian operation is not read-only");
        return 2;
    }
    match slop_core::process::run(
        Child::new("obsidian").args(args),
        Duration::from_secs(30),
        16 * 1024 * 1024,
    ) {
        Ok(out) => {
            let _ = std::io::stdout().write_all(&out.stdout);
            let _ = std::io::stderr().write_all(&out.stderr);
            out.code as u8
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 127,
        Err(_) => 1,
    }
}
