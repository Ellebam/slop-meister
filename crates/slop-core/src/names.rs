//! The program answers to two names. Whatever knows a command by the name of the program asks here, so that a rule for
//! one name holds for the other.

pub const NAMES: [&str; 2] = ["slop", "ikarus"];

/// Either name, also behind a folder.
pub fn is(program: &str) -> bool {
    NAMES.contains(&program.rsplit('/').next().unwrap_or_default())
}

/// The same command under each name. A command of another program stays alone.
pub fn both(command: &str) -> Vec<String> {
    let (program, rest) = command.split_at(command.find(' ').unwrap_or(command.len()));
    if !is(program) {
        return vec![command.to_owned()];
    }
    let folder = &program[..program.rfind('/').map_or(0, |i| i + 1)];
    NAMES
        .iter()
        .map(|name| format!("{folder}{name}{rest}"))
        .collect()
}

/// The name that started this process. A file of a release or a test has other names and counts as the first one.
pub fn called() -> &'static str {
    let program = std::env::args_os().next().unwrap_or_default();
    let file = std::path::Path::new(&program).file_name();
    NAMES
        .into_iter()
        .find(|name| file.is_some_and(|f| f == *name))
        .unwrap_or(NAMES[0])
}

/// Whether the second name took part in this start. The caller chooses the first argument freely, so the started file
/// counts too.
pub fn second() -> bool {
    #[cfg(target_os = "linux")]
    let file = {
        use std::os::unix::ffi::OsStrExt;
        let name = rustix::param::linux_execfn().to_bytes();
        Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(name)))
    };
    #[cfg(not(target_os = "linux"))]
    let file = std::env::current_exe().ok();
    called() == NAMES[1] || file.is_some_and(|f| f.file_name().is_some_and(|f| f == NAMES[1]))
}

#[test]
fn a_command_of_this_program_has_both_names() {
    for (command, expected) in [
        ("slop", vec!["slop", "ikarus"]),
        ("slop deliver", vec!["slop deliver", "ikarus deliver"]),
        ("ikarus deliver", vec!["slop deliver", "ikarus deliver"]),
        (
            "*/slop --json deliver *",
            vec!["*/slop --json deliver *", "*/ikarus --json deliver *"],
        ),
        (
            "~/.local/bin/slop deliver",
            vec!["~/.local/bin/slop deliver", "~/.local/bin/ikarus deliver"],
        ),
        ("slopmeister check", vec!["slopmeister check"]),
        ("git slop", vec!["git slop"]),
        ("/slop/git push", vec!["/slop/git push"]),
        ("", vec![""]),
    ] {
        assert_eq!(both(command), expected, "{command}");
    }
}
