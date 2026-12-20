use crate::{
    Result,
    profile::{Hook, Resolved},
};
use slop_core::Command;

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
    let hook = hook.as_ref().ok_or_else(|| format!(
        "Missing {depth} gate. In ~/.config/slop/spine.toml set the reviewed executable and arguments with a positive timeout in seconds.\n[plot.{plot}.{key}]\ncommand = [\"PROGRAM\", \"ARG\"]\ntimeout_s = 1800\nReplace PROGRAM and ARG. Check slop spine resolve --plot {plot} and repeat the original slop launch with --preflight before starting a new session."
    ))?;
    Ok((hook, depth))
}

pub fn program(tool: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(tool))
        .chain([std::path::PathBuf::from(tool)])
        .find(|file| {
            file.is_absolute()
                && file.is_file()
                && rustix::fs::access(file, rustix::fs::Access::EXEC_OK).is_ok()
        })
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
    let mut missing = vec![];
    for argv in hook.setup.iter().chain([&hook.command]) {
        let tool = argv.first().ok_or("missing gate program")?;
        if tool.contains('/') && !std::path::Path::new(tool).is_absolute() {
            continue;
        }
        if program(tool).is_none() {
            missing.push(tool.as_str());
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "Missing {depth} gate programs on this host: {}. Check PATH and repeat launch with --preflight.",
            missing.join(", ")
        ));
    }
    Ok((hook, depth))
}

pub fn run(s: &crate::lock::Session) -> Result<serde_json::Value> {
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

fn tail(bytes: &[u8]) -> String {
    static CONTROLS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]|[\p{Cc}\p{Cf}&&[^\n]]").unwrap()
    });
    static PRIVATE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)password|passwd|passphrase|token|secret|credential|api[ _-]?key|authorization|cookie|bearer\s|private[ _-]?key|://|gh[pousr]_|github_pat_|glpat-|sk-[a-z0-9]{16}|[A-Z_]{3,}\s*=[^=]").unwrap()
    });
    // Inspect whole lines before truncation so a long credential cannot lose its label.
    let decoded = String::from_utf8_lossy(bytes);
    let clean = CONTROLS.replace_all(&decoded, "");
    let lines = clean
        .lines()
        .map(|line| {
            if PRIVATE.is_match(line) {
                "[REDACTED]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    lines[lines.ceil_char_boundary(lines.len().saturating_sub(4096))..].to_owned()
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
    let save = || -> std::io::Result<_> {
        let root = crate::receipt::private_root(s).unwrap_or_else(|_| s.dir.clone());
        let mut file = tempfile::Builder::new()
            .prefix("failure-")
            .suffix(".log")
            .tempfile_in(root)?;
        writeln!(file, "{message}\nTree {}", c.tree)?;
        if let Some(out) = out {
            for (name, bytes) in [("stdout", &out.stdout), ("stderr", &out.stderr)] {
                if !bytes.is_empty() {
                    writeln!(file, "{name}:\n{}", tail(bytes))?;
                }
            }
        }
        Ok(file.keep()?.1)
    };
    match save() {
        Ok(path) => format!("{message}\nLog: {}", path.display()),
        Err(e) => format!("{message}\nCannot save private gate log: {e}"),
    }
}
