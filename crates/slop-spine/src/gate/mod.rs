use crate::{
    Result,
    profile::{Hook, Resolved},
};
use slop_core::Command;

pub(crate) mod place;

pub const COMMANDS: &[Command] = &[Command {
    path: &["spine", "gate"],
    flags: &[("cwd", 1)],
}];

fn selected(settings: &Resolved) -> Result<(&Hook, &'static str)> {
    let (hook, key, depth) = if settings.profile.stability == "high" {
        (&settings.mutation, "mutation", "mutation")
    } else {
        (&settings.gate, "gate", "standard")
    };
    let plot = &settings.plot;
    let config = || crate::home().map_or_else(|_| "~/.config/ikarus".into(), |p| p.config_shown());
    let hook = hook.as_ref().ok_or_else(|| format!(
        "Missing {depth} gate. In {}/spine.toml set the reviewed executable and arguments with a positive timeout in seconds.\n[plot.{plot}.{key}]\ncommand = [\"PROGRAM\", \"ARG\"]\ntimeout_s = 1800\nReplace PROGRAM and ARG. Check ikarus spine resolve --plot {plot} and repeat the original ikarus launch with --preflight before starting a new session. An existing workspace keeps its old settings until a launch with --redispatch --repin. Add --upgrade when it runs an older release.",
        config()
    ))?;
    Ok((hook, depth))
}

fn cargo_bin_from(
    cargo_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<std::path::PathBuf> {
    if let Some(value) = cargo_home.filter(|v| !v.is_empty()) {
        let dir = std::path::PathBuf::from(value);
        return dir.is_absolute().then(|| dir.join("bin"));
    }
    let dir = std::path::PathBuf::from(home.filter(|v| !v.is_empty())?);
    dir.is_absolute().then(|| dir.join(".cargo/bin"))
}

fn search_dirs_from(
    path: Option<&std::ffi::OsStr>,
    cargo_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    let push = |dirs: &mut Vec<std::path::PathBuf>, dir: std::path::PathBuf| {
        if dir.is_absolute() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };
    if let Some(path) = path {
        for dir in std::env::split_paths(path) {
            push(&mut dirs, dir);
        }
    }
    if let Some(dir) = cargo_bin_from(cargo_home, home) {
        push(&mut dirs, dir);
    }
    // The profile check finds client programs here too.
    if let Some(home) = home.filter(|v| !v.is_empty()) {
        push(&mut dirs, std::path::Path::new(home).join(".local/bin"));
    }
    dirs
}

fn search_dirs() -> Vec<std::path::PathBuf> {
    search_dirs_from(
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("CARGO_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

fn child_path_from(
    path: Option<&std::ffi::OsStr>,
    cargo_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<std::ffi::OsString> {
    let dirs = search_dirs_from(path, cargo_home, home);
    (!dirs.is_empty())
        .then(|| std::env::join_paths(dirs).ok())
        .flatten()
}

pub(crate) fn child_path() -> Option<std::ffi::OsString> {
    child_path_from(
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("CARGO_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

fn executable(file: &std::path::Path) -> bool {
    file.is_absolute()
        && file.is_file()
        && rustix::fs::access(file, rustix::fs::Access::EXEC_OK).is_ok()
}

fn program_in(tool: &str, dirs: &[std::path::PathBuf]) -> Option<std::path::PathBuf> {
    if tool.is_empty() {
        return None;
    }
    let path = std::path::Path::new(tool);
    if path.is_absolute() {
        return executable(path).then(|| path.to_path_buf());
    }
    if tool.contains('/') {
        return None;
    }
    dirs.iter()
        .map(|dir| dir.join(tool))
        .find(|file| executable(file))
}

pub(crate) fn sanitize(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            // Control characters drive the terminal, and these format characters reorder or hide text.
            '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}' => c.escape_debug().to_string(),
            _ if c.is_control() => c.escape_debug().to_string(),
            _ => c.to_string(),
        })
        .collect()
}

fn sanitize_dir(dir: &std::path::Path) -> String {
    sanitize(&dir.to_string_lossy())
}

fn format_dirs(dirs: &[std::path::PathBuf]) -> String {
    if dirs.is_empty() {
        "none".into()
    } else {
        dirs.iter()
            .map(|dir| sanitize_dir(dir))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub fn program(tool: &str) -> Option<std::path::PathBuf> {
    program_in(tool, &search_dirs())
}

pub fn service_login(id: &str, output: &process::Output) -> bool {
    output.code == 0
        || (id == "glab"
            && output.code != 124
            && [&output.stdout, &output.stderr]
                .iter()
                .any(|b| String::from_utf8_lossy(b).contains("Logged in to ")))
}

// The launcher calls this before allocating a worker. Relative scripts live in
// the candidate and can only be checked after checkout.
pub fn required(settings: &Resolved) -> Result<(&Hook, &'static str)> {
    let (hook, depth) = selected(settings)?;
    let dirs = search_dirs();
    let mut missing = vec![];
    for argv in hook.setup.iter().chain([&hook.command]) {
        let argv = place::one(argv).unwrap_or(argv);
        let tool = argv.first().ok_or("missing gate program")?;
        if tool.contains('/') && !std::path::Path::new(tool).is_absolute() {
            continue;
        }
        if program_in(tool, &dirs).is_none() {
            missing.push(tool.as_str());
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "Missing {depth} gate programs on this host: {}. Searched: {}. Check PATH and repeat launch with --preflight.",
            missing.join(", "),
            format_dirs(&dirs),
        ));
    }
    Ok((hook, depth))
}

pub fn run(s: &crate::lock::Session) -> Result<serde_json::Value> {
    if s.launch.directory {
        return Err("directory session has no Git repository".into());
    }
    let (hook, depth) = selected(&s.settings)?;
    // The gate owns this CLI process. Give Git, setup and tests the same private defaults.
    let previous = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    let result = crate::receipt::hook(s, "gate", hook, depth);
    rustix::process::umask(previous);
    result
}

use slop_core::api::process;
use std::{io::Write, sync::LazyLock, time::Duration};

pub fn version(stdout: &[u8]) -> Option<String> {
    static VERSION: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\bv?[0-9]+\.[0-9]+(?:\.[0-9]+)?\b").unwrap());
    VERSION
        .find(&String::from_utf8_lossy(stdout))
        .map(|m| m.as_str().to_owned())
}

fn runtime(tool: &str) -> String {
    let version = program(tool)
        .and_then(|path| {
            process::run(
                std::process::Command::new(path).arg("--version"),
                Duration::from_secs(2),
                4096,
            )
            .ok()
        })
        .filter(|o| o.code == 0)
        .and_then(|o| version(&o.stdout));
    format!("{tool} {}", version.as_deref().unwrap_or("unavailable"))
}

fn redact(bytes: &[u8]) -> String {
    static CONTROLS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]|[\p{Cc}\p{Cf}&&[^\n]]").unwrap()
    });
    static PRIVATE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)password|passwd|passphrase|token|secret|credential|api[ _-]?key|authorization|cookie|bearer\s|private[ _-]?key|gh[pousr]_|github_pat_|glpat-|sk-[a-z0-9]{16}|[A-Z_]{3,}\s*=[^=]").unwrap()
    });
    // An address of this computer names no other place. Without a path, a later `@` can make it the
    // user name of another host.
    static LOCAL: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r#"://(?:127\.0\.0\.1|(?i-u:localhost))(?::[0-9]+)?(?:[/?#]|["')]*(?:\s[^@]*)?$)"#,
        )
        .unwrap()
    });
    let decoded = String::from_utf8_lossy(bytes);
    let clean = CONTROLS.replace_all(&decoded, "");
    clean
        .lines()
        .map(|line| {
            let shown = match line.matches("://").count() {
                0 => true,
                1 => LOCAL.is_match(line),
                _ => false,
            };
            if !shown || PRIVATE.is_match(line) {
                "[REDACTED]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// Name only the innermost task of each line, because the rest is command output.
fn failed_tasks(stderr: &str) -> Vec<&str> {
    static FAILED: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?m)^(?:task: Failed to run task "([^"\n]{1,100})":? ?)+"#).unwrap()
    });
    let mut names: Vec<_> = FAILED
        .captures_iter(stderr)
        .map(|c| c.extract::<1>().1[0])
        .collect();
    names.split_off(names.len().saturating_sub(4))
}

pub(crate) fn failure(
    s: &crate::lock::Session,
    c: &crate::candidate::Candidate,
    reason: &str,
    out: Option<&process::Output>,
) -> String {
    let versions = ["node", "npm", "rustc", "cargo"].map(runtime).join(", ");
    let mut message = format!("{reason}\nBase {}. Runtimes: {versions}.", c.base);
    if out.is_some_and(|o| o.code == 124) {
        message.push_str(" The gate may have timed out.");
    }
    let streams = out.map(|o| [("stdout", redact(&o.stdout)), ("stderr", redact(&o.stderr))]);
    if let Some([_, (_, stderr)]) = &streams {
        let names = failed_tasks(stderr);
        if !names.is_empty() {
            message.push_str(&format!("\nFailed tasks: {}.", names.join(", ")));
        }
    }
    let save = || -> std::io::Result<_> {
        let root = crate::receipt::private_root(s).unwrap_or_else(|_| s.dir.clone());
        let mut file = tempfile::Builder::new()
            .prefix("failure-")
            .suffix(".log")
            .tempfile_in(root)?;
        writeln!(file, "{message}\nTree {}", c.tree)?;
        for (name, text) in streams.iter().flatten() {
            if !text.is_empty() {
                writeln!(file, "{name}:\n{text}")?;
            }
        }
        Ok(file.keep()?.1)
    };
    match save() {
        Ok(path) => format!("{message}\nLog: {}", path.display()),
        Err(e) => format!("{message}\nCannot save private gate log: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        ffi::OsStr,
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        path::PathBuf,
    };

    #[test]
    fn search_dirs_adds_cargo_bin_and_filters_relative_and_duplicates() {
        let dirs = search_dirs_from(
            Some(OsStr::new("/usr/bin:rel::/bin:/usr/bin")),
            None,
            Some(OsStr::new("/u/me")),
        );
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/usr/bin"),
                PathBuf::from("/bin"),
                PathBuf::from("/u/me/.cargo/bin"),
                PathBuf::from("/u/me/.local/bin"),
            ]
        );
        assert_eq!(
            format_dirs(&dirs),
            "/usr/bin, /bin, /u/me/.cargo/bin, /u/me/.local/bin"
        );

        let dedup = search_dirs_from(
            Some(OsStr::new("/usr/bin:/u/me/.cargo/bin")),
            None,
            Some(OsStr::new("/u/me")),
        );
        assert_eq!(
            dedup,
            vec![
                PathBuf::from("/usr/bin"),
                PathBuf::from("/u/me/.cargo/bin"),
                PathBuf::from("/u/me/.local/bin"),
            ]
        );

        let custom = search_dirs_from(
            Some(OsStr::new("/usr/bin")),
            Some(OsStr::new("/custom/cargo")),
            Some(OsStr::new("/u/me")),
        );
        assert_eq!(
            custom,
            vec![
                PathBuf::from("/usr/bin"),
                PathBuf::from("/custom/cargo/bin"),
                PathBuf::from("/u/me/.local/bin"),
            ]
        );

        let relative_cargo = search_dirs_from(
            Some(OsStr::new("/usr/bin")),
            Some(OsStr::new("relative")),
            Some(OsStr::new("/u/me")),
        );
        assert_eq!(
            relative_cargo,
            vec![PathBuf::from("/usr/bin"), PathBuf::from("/u/me/.local/bin")]
        );

        let empty_cargo = search_dirs_from(
            Some(OsStr::new("/usr/bin")),
            Some(OsStr::new("")),
            Some(OsStr::new("/u/me")),
        );
        assert_eq!(
            empty_cargo,
            vec![
                PathBuf::from("/usr/bin"),
                PathBuf::from("/u/me/.cargo/bin"),
                PathBuf::from("/u/me/.local/bin"),
            ]
        );

        let empty = search_dirs_from(Some(OsStr::new("")), None, None);
        assert!(empty.is_empty());
        assert_eq!(format_dirs(&empty), "none");

        let tainted = format_dirs(&[PathBuf::from("/tmp/a\x1bb/\u{202e}c")]);
        assert!(!tainted.contains('\x1b') && !tainted.contains('\u{202e}'));
        assert!(tainted.contains("\\u{1b}") && tainted.contains("\\u{202e}"));
    }

    #[test]
    fn a_local_address_shows_its_line() {
        for line in [
            "Failed to fetch dynamically imported module: http://127.0.0.1:41873/frames.mjs",
            "GET http://localhost/ failed",
            "open 'http://localhost:8080'",
            "listens on http://127.0.0.1",
            "server (http://localhost:80) stopped",
            "GET http://LOCALHOST:80/@vite/client",
        ] {
            assert_eq!(redact(line.as_bytes()), line);
        }
    }

    #[test]
    fn every_other_address_hides_its_line() {
        for line in [
            "GET https://example.org/a",
            "GET http://127.0.0.2/a",
            "GET http://user:word@127.0.0.1/a",
            "GET http://user@localhost:80/a",
            "GET http://127.0.0.1:word@example.org/a",
            "GET http://localhost:80@example.org/a",
            "GET http://127.0.0.1'a@example.org/a",
            "GET http://localhost)@example.org/a",
            "GET http://localhost\"a:word@example.org/a",
            "GET http://localhost a:word@example.org/a",
            "GET http://localhost\u{a0}a@example.org/a",
            "GET http://localho\u{17f}t/a",
            "GET http://127.0.0.1.example.org/a",
            "GET http://localhost.example.org/a",
            "GET http://localhost-a.example.org",
            "GET http://127.0.0.1/a from https://example.org/b",
            "GET http://127.0.0.1/a from http://localhost/b",
            "GET http://127.0.0.1/a?next=https://example.org",
            "GET http://127.0.0.1/token/a",
            "GET http://localhost:80/a?api_key=a",
        ] {
            assert_eq!(redact(line.as_bytes()), "[REDACTED]", "{line}");
        }
    }

    #[test]
    fn child_path_filters_relative_entries_and_appends_cargo_bin() {
        assert_eq!(
            child_path_from(
                Some(OsStr::new("rel:/usr/bin::/bin")),
                None,
                Some(OsStr::new("/u/me")),
            ),
            Some(std::ffi::OsString::from(
                "/usr/bin:/bin:/u/me/.cargo/bin:/u/me/.local/bin"
            ))
        );
        assert_eq!(
            child_path_from(
                Some(OsStr::new("rel:/usr/bin:/u/me/.cargo/bin/:/bin")),
                None,
                Some(OsStr::new("/u/me")),
            ),
            Some(std::ffi::OsString::from(
                "/usr/bin:/u/me/.cargo/bin/:/bin:/u/me/.local/bin"
            ))
        );
        assert_eq!(
            child_path_from(
                Some(OsStr::new("/usr/bin")),
                Some(OsStr::new("/opt/cargo")),
                Some(OsStr::new("/u/me")),
            ),
            Some(std::ffi::OsString::from(
                "/usr/bin:/opt/cargo/bin:/u/me/.local/bin"
            ))
        );
        assert_eq!(
            child_path_from(
                Some(OsStr::new("/usr/bin")),
                Some(OsStr::new("rel")),
                Some(OsStr::new("/u/me")),
            ),
            Some(std::ffi::OsString::from("/usr/bin:/u/me/.local/bin"))
        );
        assert_eq!(child_path_from(Some(OsStr::new("rel")), None, None), None);
    }

    #[test]
    fn program_in_finds_executable_symlink_and_rejects_invalid_entries() {
        let dir = tempfile::tempdir().unwrap();
        let cargo_bin = dir.path().join(".cargo/bin");
        fs::create_dir_all(&cargo_bin).unwrap();
        let rustup = cargo_bin.join("rustup");
        fs::write(&rustup, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&rustup, fs::Permissions::from_mode(0o700)).unwrap();
        let cargo = cargo_bin.join("cargo");
        symlink("rustup", &cargo).unwrap();

        let plain = cargo_bin.join("plain");
        fs::write(&plain, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&plain, fs::Permissions::from_mode(0o600)).unwrap();
        symlink("missing-target", cargo_bin.join("broken")).unwrap();
        fs::create_dir(cargo_bin.join("subdir")).unwrap();

        let dirs = vec![cargo_bin.clone()];
        assert_eq!(program_in("cargo", &dirs), Some(cargo.clone()));
        assert_eq!(program_in("plain", &dirs), None);
        assert_eq!(program_in("broken", &dirs), None);
        assert_eq!(program_in("subdir", &dirs), None);
        assert_eq!(program_in("sub/cargo", &dirs), None);
        assert_eq!(program_in("", &dirs), None);
        assert_eq!(program_in(cargo.to_str().unwrap(), &[]), Some(cargo));
    }
}
