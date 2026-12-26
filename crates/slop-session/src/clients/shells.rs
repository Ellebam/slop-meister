//! The user's shell files can put another `op` before the pinned one. The files here run them first
//! and then find the pinned one again. The user's own files stay as they are.
use super::{quote, sanitize_text, write};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const ZSH: [&str; 5] = [".zshenv", ".zprofile", ".zshrc", ".zlogin", ".zlogout"];

/// Write the startup files into `dir` and return the lines of a launch command that use them.
/// `pin` is the folder that holds only the pinned `op`.
pub(super) fn keep(dir: &Path, pin: &Path) -> Result<String, String> {
    crate::launch::pin::ensure(dir)?;
    let text = |path: &Path| path.to_str().map(quote).ok_or("invalid op path");
    let (own, first, op) = (text(dir)?, text(pin)?, text(&pin.join("op"))?);
    let history = text(&dir.join(".zsh_history"))?;
    for name in ZSH {
        // The first file sees how the shell was started. Later the user's .zshenv can have chosen
        // another folder, and the system's zprofile of macOS can have put other folders first.
        let begin = if name == ".zshenv" {
            format!(
                r#"_ikarus_zdotdir=${{IKARUS_ZDOTDIR-}}
if [[ "$(whence -p op)" == {op} ]]; then _ikarus_op=1; else _ikarus_op=; fi
"#
            )
        } else {
            String::new()
        };
        // The system's zshrc of macOS puts the history into the folder of these files.
        let file = format!(
            r#"# Ikarus runs your own {name} here and then finds the op of this session again.
{begin}if [[ -n ${{_ikarus_zdotdir-}} ]]; then ZDOTDIR=$_ikarus_zdotdir; else unset ZDOTDIR; fi
if [[ ${{HISTFILE-}} == {history} ]]; then HISTFILE=${{ZDOTDIR:-${{HOME-}}}}/.zsh_history; fi
if [[ -r ${{ZDOTDIR:-${{HOME-}}}}/{name} ]]; then source "${{ZDOTDIR:-${{HOME-}}}}/{name}"; fi
if [[ -n ${{_ikarus_op-}} && "$(whence -p op)" != {op} ]]; then PATH={first}${{PATH:+:$PATH}}; fi
_ikarus_zdotdir=${{ZDOTDIR-}}
export ZDOTDIR={own}
"#
        );
        write(&dir.join(name), &file, 0o600)?;
    }
    let env = dir.join("bash_env");
    let file = text(&env)?;
    // Bash reads this after the profile of a login shell and never in an interactive shell.
    // Without a login only the user's own BASH_ENV can have changed PATH.
    let bash = format!(
        r#"# Ikarus runs your own BASH_ENV here and then finds the op of this session again.
if shopt -q login_shell; then _ikarus_op=1
elif [ -z "${{IKARUS_BASH_ENV-}}" ]; then return 0
elif [ "$(type -P op)" = {op} ]; then _ikarus_op=1
else _ikarus_op=; fi
if [ -n "${{IKARUS_BASH_ENV-}}" ]; then
  # Bash expands this value as if in quotes. With one of its own it is taken as it is.
  case $IKARUS_BASH_ENV in
    *[\"\\]*) _ikarus_file=$IKARUS_BASH_ENV ;;
    *) eval "_ikarus_file=\"$IKARUS_BASH_ENV\"" ;;
  esac
  case $_ikarus_file in */*) ;; *) _ikarus_file=./$_ikarus_file ;; esac
  if [ -f "$_ikarus_file" ]; then . "$_ikarus_file"; fi
fi
if [ -n "${{_ikarus_op-}}" ] && [ "$(type -P op)" != {op} ]; then PATH={first}${{PATH:+:$PATH}}; fi
unset _ikarus_op _ikarus_file
"#
    );
    write(&env, &bash, 0o600)?;
    // In a session that starts another one the first values are the user's.
    Ok(format!(
        r#"case ${{ZDOTDIR-}} in */slop/shell-*) ;; *) IKARUS_ZDOTDIR=${{ZDOTDIR-}} ;; esac
case ${{BASH_ENV-}} in */slop/shell-*) ;; *) IKARUS_BASH_ENV=${{BASH_ENV-}} ;; esac
export IKARUS_ZDOTDIR IKARUS_BASH_ENV PATH={first}"${{PATH:+:$PATH}}" ZDOTDIR={own} BASH_ENV={file}
"#
    ))
}

/// One line for each shell that would still find another `op` in a session of this release.
/// It works in a folder of its own, so a preflight leaves nothing behind.
pub(crate) fn other_op(binary: &Path) -> Result<Vec<String>, String> {
    const FAILED: &str = "cannot prepare the op check";
    // The usual folder for this is behind a link on macOS and can have a colon in its name.
    let state = crate::workspace::home()?.state();
    let temp = tempfile::tempdir_in(state).map_err(|_| FAILED)?;
    let pin = temp.path().join("op");
    crate::launch::pin::ensure(&pin)?;
    let pinned = pin.join("op");
    std::os::unix::fs::symlink(binary, &pinned).map_err(|_| FAILED)?;
    let start = keep(&temp.path().join("shell"), &pin)? + "exec \"$0\" \"$@\"\n";
    let mut shells: Vec<PathBuf> = vec![];
    for shell in std::env::var_os("SHELL")
        .map(PathBuf::from)
        .into_iter()
        .chain(["/bin/zsh", "/bin/bash"].map(PathBuf::from))
        .chain(super::command::newer_bash().map(PathBuf::from))
    {
        let known = |s: &PathBuf| s.canonicalize().ok() == shell.canonicalize().ok();
        if shell.is_absolute() && shell.is_file() && !shells.iter().any(known) {
            shells.push(shell);
        }
    }
    // The clients open a shell for a command with one of these.
    let look = |shell: &Path, form: &str| {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", &start]).arg(shell);
        cmd.args([form, "echo \"ikarus-op=$(command -v op)\""]);
        let out = slop_core::api::process::run(&mut cmd, Duration::from_secs(10), 1024 * 1024);
        let out = out.map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
        let found = out.as_deref().unwrap_or_default().lines();
        let found = found
            .filter_map(|l| l.strip_prefix("ikarus-op="))
            .next_back();
        let shell = sanitize_text(&shell.to_string_lossy(), 400);
        let what = match found {
            Some(path) if Path::new(path) == pinned => return None,
            Some(path) if path.starts_with('/') => sanitize_text(path, 400),
            // The text of an alias can hold a secret.
            Some(name) if !name.is_empty() => "an alias or function named op".into(),
            Some(_) => "no op".into(),
            None => return Some(format!("{shell} {form} did not say which op it finds")),
        };
        Some(format!(
            "{shell} {form} finds {what} instead of the op of this session, so a secret request from there can fail. Look in the startup files of this shell"
        ))
    };
    let look = &look;
    Ok(std::thread::scope(|scope| {
        let start = |shell| ["-c", "-lc"].map(|form| scope.spawn(move || look(shell, form)));
        let started: Vec<_> = shells.iter().map(|shell| start(shell)).collect();
        let ended = started
            .into_iter()
            .map(|both| both.map(|t| t.join().unwrap()));
        // One line is enough for a shell.
        ended
            .filter_map(|both| both.into_iter().flatten().next())
            .collect()
    }))
}
