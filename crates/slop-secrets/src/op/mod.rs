pub(crate) mod bot;
use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["op", "run"],
        flags: &[("env-file", 1)],
    },
    Command {
        path: &["op", "tier-two"],
        flags: &[("reason", 1), ("require-home-assistant", 0)],
    },
    Command {
        path: &["op", "desktop"],
        flags: &[],
    },
];

use slop_core::api::{config::Config, paths::Paths, state};
use slop_policy::api::{Decision, wrapped_command};
use std::{
    env, ffi::OsString, os::unix::process::CommandExt, path::Path, process::Command as Child,
};

const TOKEN: &str = "OP_SERVICE_ACCOUNT_TOKEN";
const INSIDE: &str = "SLOPMEISTER_OP_RUN";
const MARK: &str = "SLOPMEISTER_SECRET_BROKER";
const OVERRIDES: [&str; 4] = [
    TOKEN,
    "OP_RUN_NO_MASKING",
    "OP_CONNECT_HOST",
    "OP_CONNECT_TOKEN",
];

pub(crate) fn enabled(key: &str) -> bool {
    env::var_os("HOME")
        .and_then(|home| Paths::new(Path::new(&home)).ok())
        .and_then(|paths| Config::load(&paths, []).ok())
        .is_some_and(|c| c.get(&format!("features.{key}")).and_then(|v| v.as_bool()) == Some(true))
}

use crate::{
    action::profile,
    approval::{self, Request, origin::WORKSPACE},
    env as inputs, metadata,
    tier::{self, Result},
};
use std::{io::Read, os::unix::fs::MetadataExt, path::PathBuf};
const ROUTE: &str = "SLOPMEISTER_OP_ROUTE";
const PHONE_ONLY: &str = "tier-two-home-assistant";
const REASON: &str = "SECRET_ASK_REASON";
const BAD_ROOT: &str = "private temporary root is unavailable";
const DENIED: &str = "command is denied in this session";
const MISSING: &str = "the 1Password CLI is not installed on this machine";

// Copies of the retired helper can survive elsewhere on PATH.
fn provider_file(path: &Path) -> bool {
    const LEGACY: &[u8] = b"slopmeister.session.secret_run";
    let mut prefix = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(4096).read_to_end(&mut prefix))
        .is_ok()
        && !prefix.windows(LEGACY.len()).any(|s| s == LEGACY)
}

fn binary() -> Result<PathBuf> {
    let identity = |m: std::fs::Metadata| (m.dev(), m.ino());
    let own = env::current_exe()
        .and_then(|p| p.metadata())
        .map(identity)
        .map_err(|_| MISSING)?;
    // The installed helper can be the old Python shim or a different Rust release.
    let helper = tier::home()?.join(".local/bin/op");
    let installed = helper.metadata().ok().map(identity);
    env::split_paths(&env::var_os("PATH").ok_or(MISSING)?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("op"))
        .filter(|p| p != &helper)
        .filter_map(|p| p.canonicalize().ok())
        .find(|p| {
            !p.ends_with("slop")
                && p.metadata().is_ok_and(|m| {
                    let executable = m.is_file() && m.mode() & 0o111 != 0;
                    let id = identity(m);
                    executable && id != own && Some(id) != installed && provider_file(p)
                })
        })
        .ok_or(MISSING)
}
fn normalized(bin: impl AsRef<std::ffi::OsStr>) -> Child {
    let mut cmd = Child::new(bin);
    for k in OVERRIDES {
        cmd.env_remove(k);
    }
    cmd
}
fn exec(mut cmd: Child) -> Result<u8> {
    let _ = cmd.exec();
    Err("command could not start")
}
/// The SHA-256 of the list of denied commands that the launcher wrote into the workspace.
fn delivered(ws: &Path) -> Option<String> {
    let saved = state::load::<serde_json::Value>(&profile::state_file(ws).ok()?).ok()?;
    saved["files"][".claude/access-settings.json"][0]
        .as_str()
        .map(str::to_owned)
}
fn guard(args: &[String]) -> Result<()> {
    let args = args.iter().map(OsString::from).collect::<Vec<_>>();
    let ws = env::var_os(WORKSPACE);
    let ws = ws.as_deref().map(Path::new);
    // Without a saved digest the empty one matches no file, so the command is denied.
    let digest = ws.and_then(delivered).unwrap_or_default();
    let ws = ws.map(|ws| (ws, digest.as_str()));
    if wrapped_command(&args, ws) == Decision::Deny {
        return Err(DENIED);
    }
    Ok(())
}
fn private_root(runtime: Option<&std::ffi::OsStr>) -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    let path = {
        let _ = runtime;
        let output = Child::new("/usr/bin/getconf")
            .env_clear()
            .arg("DARWIN_USER_TEMP_DIR")
            .output()
            .map_err(|_| BAD_ROOT)?;
        PathBuf::from(
            String::from_utf8(output.stdout)
                .map_err(|_| BAD_ROOT)?
                .trim_end(),
        )
    };
    #[cfg(not(target_os = "macos"))]
    let path = PathBuf::from(runtime.ok_or(BAD_ROOT)?);
    let meta = path.symlink_metadata().map_err(|_| BAD_ROOT)?;
    if !path.is_absolute()
        || !meta.is_dir()
        || meta.mode() & 0o7777 != 0o700
        || meta.uid() != rustix::process::getuid().as_raw()
    {
        return Err(BAD_ROOT);
    }
    if let Some(ws) = env::var_os(WORKSPACE)
        && path
            .canonicalize()
            .map_err(|_| BAD_ROOT)?
            .starts_with(Path::new(&ws).canonicalize().map_err(|_| BAD_ROOT)?)
    {
        return Err(BAD_ROOT);
    }
    Ok(path)
}
pub(crate) fn provider(root: &Path) -> Result<Child> {
    let mut cmd = normalized(binary()?);
    cmd.env("TMPDIR", root).env("XDG_RUNTIME_DIR", root);
    Ok(cmd)
}
pub(crate) fn approval_for(
    cmd: &mut Child,
    r: Request<'_>,
    selected: &str,
) -> Result<Option<String>> {
    let route = env::var(ROUTE);
    if !matches!(route.as_deref(), Ok("tier-two" | PHONE_ONLY)) {
        return Err("a tier-two secret needs Home Assistant approval");
    }
    match approval::request(r, || false)? {
        approval::Outcome::Approved => {
            let token = tier::token(selected)?;
            cmd.env(TOKEN, &token)
                .env("OP_BIOMETRIC_UNLOCK_ENABLED", "false");
            Ok(Some(token))
        }
        approval::Outcome::Unreachable if route.as_deref() == Ok(PHONE_ONLY) => {
            Err("Home Assistant is required but unreachable")
        }
        approval::Outcome::Unreachable => {
            eprintln!(
                "op: Home Assistant unavailable, requesting access through the 1Password app"
            );
            for (name, _) in env::vars_os() {
                if name == "OP_SESSION" || name.as_encoded_bytes().starts_with(b"OP_SESSION_") {
                    cmd.env_remove(name);
                }
            }
            cmd.env_remove(TOKEN)
                .env("OP_BIOMETRIC_UNLOCK_ENABLED", "true");
            Ok(None)
        }
    }
}
fn resolve(args: &[String], bot: bool) -> Result<u8> {
    let desktop = env::var(ROUTE).as_deref() == Ok("desktop");
    let (files, child) = if desktop {
        let split = args.iter().position(|a| a == "--").unwrap_or(args.len());
        if args[..split]
            .iter()
            .any(|a| a.split('=').next() == Some("--no-masking"))
        {
            return Err("desktop masking is required");
        }
        if split + 1 >= args.len() {
            let mut cmd = provider(&private_root(env::var_os("XDG_RUNTIME_DIR").as_deref())?)?;
            cmd.arg("run").args(args);
            return exec(cmd);
        }
        for (i, flag) in args.iter().enumerate().skip(split) {
            if flag == "--" {
                guard(&args[i + 1..])?;
                if i == 0
                    || !args[i - 1].starts_with('-')
                    || args[i - 1] == "--"
                    || args[i - 1].contains('=')
                {
                    break;
                }
            }
        }
        (vec![], &args[split + 1..])
    } else {
        let (files, child) = inputs::parse(args)?;
        guard(child)?;
        (files, child)
    };
    let input = if desktop {
        inputs::Inputs::default()
    } else {
        inputs::collect(files)?
    };
    let required = env::var(ROUTE).as_deref() == Ok(PHONE_ONLY);
    if !desktop && !required && input.references.is_empty() {
        let mut cmd = normalized(&child[0]);
        cmd.args(&child[1..]).envs(input.values).env(INSIDE, "1");
        return exec(cmd);
    }
    let original = |key: &str| {
        if !desktop && let Some(v) = input.values.get(key) {
            return Some(OsString::from(v));
        }
        env::var_os(key)
    };
    let root = private_root(original("XDG_RUNTIME_DIR").as_deref())?;
    if bot
        && root
            .canonicalize()
            .map_err(|_| BAD_ROOT)?
            .starts_with(env::current_dir().map_err(|_| BAD_ROOT)?)
    {
        return Err(BAD_ROOT);
    }
    let mut cmd = provider(&root)?;
    cmd.arg("run");
    if desktop {
        cmd.args(&args[..args.len() - child.len() - 1]);
    } else {
        let selected = tier::select(
            input
                .references
                .iter()
                .map(|(_, r)| r[5..].split('/').next().unwrap()),
        )?;
        if required && selected != "tier-two" {
            return Err("a tier-two reference is required");
        }
        cmd.envs(&input.values);
        if selected == "tier-two" {
            approval_for(
                &mut cmd,
                Request {
                    reason: &env::var(REASON).unwrap_or_default(),
                    args: child,
                    references: &input.references,
                    files: &input.files,
                    literals: &input.literals,
                },
                selected,
            )?;
        } else {
            cmd.env(TOKEN, tier::token(selected)?);
        }
        if bot {
            cmd.env("OP_BIOMETRIC_UNLOCK_ENABLED", "false");
            #[cfg(target_os = "macos")]
            cmd.env("HOME", "/var/empty")
                .env("XDG_CONFIG_HOME", tier::home()?.join(".config"));
        }
        cmd.env(INSIDE, "1");
    }
    cmd.args([
        "--",
        "/usr/bin/env",
        "-u",
        TOKEN,
        "-u",
        "TMPDIR",
        "-u",
        "XDG_RUNTIME_DIR",
    ]);
    for key in ["TMPDIR", "XDG_RUNTIME_DIR"] {
        if let Some(value) = original(key) {
            let mut assignment = OsString::from(format!("{key}="));
            assignment.push(value);
            cmd.arg(assignment);
        }
    }
    #[cfg(target_os = "macos")]
    if bot {
        cmd.arg(format!("HOME={}", tier::home()?.display()));
    }
    cmd.args(child);
    exec(cmd)
}
fn choose(name: &str, mut args: &[String]) -> Result<u8> {
    let reason =
        if name == "tier-two" && args.first().is_some_and(|s| s == "--reason") && args.len() > 1 {
            let reason = &args[1];
            args = &args[2..];
            Some(reason)
        } else {
            None
        };
    let route = if name == "tier-two"
        && args
            .first()
            .is_some_and(|s| s == "--require-home-assistant")
    {
        args = &args[1..];
        if env::var_os(WORKSPACE).is_none()
            || !matches!(args, [_, op, run, ..] if op == "op" && run == "run")
        {
            return Err("Home Assistant only mode requires op run in a launched worker");
        }
        PHONE_ONLY
    } else {
        name
    };
    if args.len() < 2 || args[0] != "--" {
        return Err("put -- and the command after it");
    }
    if [ROUTE, INSIDE]
        .iter()
        .any(|k| env::var_os(k).is_some_and(|v| !v.is_empty()))
    {
        return Err("route must be the outermost command");
    }
    if name == "desktop"
        && args.get(1).is_some_and(|s| s == "op")
        && args.get(2).is_some_and(|s| s == "run")
        && args[3..]
            .iter()
            .take_while(|s| *s != "--")
            .any(|s| s.split('=').next() == Some("--no-masking"))
    {
        return Err("desktop masking is required");
    }
    guard(&args[1..])?;
    let mut cmd = normalized(&args[1]);
    cmd.args(&args[2..]).env(ROUTE, route);
    if let Some(r) = reason {
        cmd.env(REASON, r);
    }
    exec(cmd)
}
fn dispatch(args: &[OsString]) -> Result<u8> {
    let marked = env::var(MARK).as_deref() == Ok("1");
    let bot = !marked && bot::installed()?.is_some();
    if !marked && !bot {
        if args.first().is_some_and(|s| s == "tier-two") {
            return Err("this unmarked shell cannot use launcher identity");
        }
        let mut cmd = Child::new(binary()?);
        cmd.args(args);
        return exec(cmd);
    }
    if !enabled("onepassword") {
        return Err("onepassword is disabled");
    }
    let args = args
        .iter()
        .map(|s| s.to_str().map(str::to_owned).ok_or("invalid argument"))
        .collect::<Result<Vec<_>>>()?;
    let Some((name, rest)) = args.split_first() else {
        return Err("missing command");
    };
    if bot && (name != "run" || env::var_os(ROUTE).is_some()) {
        return Err(DENIED);
    }
    match name.as_str() {
        "run" => resolve(rest, bot),
        "desktop" | "tier-two" => choose(name, rest),
        "metadata" => metadata::run(rest),
        _ => {
            if args.iter().any(|s| s == "run") {
                return Err(DENIED);
            }
            guard(&[vec!["op".into()], args.clone()].concat())?;
            let mut cmd = provider(&private_root(env::var_os("XDG_RUNTIME_DIR").as_deref())?)?;
            cmd.args(args);
            exec(cmd)
        }
    }
}
pub(crate) fn run(args: &[OsString]) -> u8 {
    dispatch(args).unwrap_or_else(|e| {
        eprintln!("op: {e}");
        match e {
            "onepassword is disabled" | "home_assistant is disabled" => 78,
            "command could not start" | MISSING => 127,
            "put -- and the command after it" | "desktop masking is required" | BAD_ROOT => 2,
            _ => 1,
        }
    })
}
pub(crate) fn metadata_provider() -> Result<Child> {
    if env::var(ROUTE).as_deref() == Ok("desktop") {
        return Err("metadata requires tier approval");
    }
    provider(&private_root(env::var_os("XDG_RUNTIME_DIR").as_deref())?)
}
