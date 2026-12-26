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
    // Bash expands the value of BASH_ENV, also in the name of a folder.
    let mut env_name = String::new();
    for c in dir
        .join("bash_env")
        .to_str()
        .ok_or("invalid op path")?
        .chars()
    {
        if matches!(c, '$' | '`' | '\\') {
            env_name.push('\\');
        }
        env_name.push(c);
    }
    let env_name = quote(&env_name);
    let history = text(&dir.join(".zsh_history"))?;
    for name in ZSH {
        // The first file sees with which op the shell was started. Later the user's .zshenv can have chosen
        // another folder, and the system's zprofile of macOS can have put other folders first.
        let begin = if name == ".zshenv" {
            format!(
                r#"_ikarus_zdotdir=${{IKARUS_ZDOTDIR-}}
if [[ :${{PATH-}}: == *:{first}:* ]]; then _ikarus_op=$(whence -p op) || _ikarus_op=; else _ikarus_op=; fi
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
if [[ -n ${{_ikarus_op-}} && "$(whence -p op)" != "$_ikarus_op" ]]; then PATH=${{_ikarus_op:h}}${{PATH:+:$PATH}}; fi
_ikarus_zdotdir=${{ZDOTDIR-}}
if [[ ${{(t)ZDOTDIR-}} == *export* ]]; then export IKARUS_ZDOTDIR=$ZDOTDIR; else export IKARUS_ZDOTDIR=; fi
export ZDOTDIR={own}
"#
        );
        write(&dir.join(name), &file, 0o600)?;
    }
    let env = dir.join("bash_env");
    // Bash reads this after the profile of a login shell and never in an interactive shell.
    // Without a login only the user's own BASH_ENV can have changed PATH.
    let bash = format!(
        r#"# Ikarus runs your own BASH_ENV here and then finds the op of this session again.
if shopt -q login_shell; then _ikarus_op={op}
elif [ -z "${{IKARUS_BASH_ENV-}}" ]; then return 0
else case :${{PATH-}}: in *:{first}:*) _ikarus_op=$(type -P op) || _ikarus_op= ;; *) _ikarus_op= ;; esac; fi
if [ -n "${{IKARUS_BASH_ENV-}}" ]; then
  # Bash expands this value as if in quotes, and a quote in it is a plain sign.
  _ikarus_file=${{IKARUS_BASH_ENV//\"/\\\"}}
  case $IKARUS_BASH_ENV in
    *\\*) _ikarus_file=$IKARUS_BASH_ENV ;;
    *) _ikarus_file=$(set +u; eval "printf %s \"$_ikarus_file\"") ;;
  esac
  case $_ikarus_file in */*) ;; *) _ikarus_file=./$_ikarus_file ;; esac
  if [ -f "$_ikarus_file" ]; then . "$_ikarus_file"; fi
fi
if [ -n "${{_ikarus_op-}}" ] && [ "$(type -P op)" != "$_ikarus_op" ]; then PATH=${{_ikarus_op%/*}}${{PATH:+:$PATH}}; fi
unset _ikarus_op _ikarus_file
"#
    );
    write(&env, &bash, 0o600)?;
    // In a session that starts another one the first values are the user's.
    Ok(format!(
        r#"case ${{ZDOTDIR-}} in */.local/state/slop/shell-*) ;; *) IKARUS_ZDOTDIR=${{ZDOTDIR-}} ;; esac
case ${{BASH_ENV-}} in */.local/state/slop/shell-*) ;; *) IKARUS_BASH_ENV=${{BASH_ENV-}} ;; esac
export IKARUS_ZDOTDIR IKARUS_BASH_ENV PATH={first}"${{PATH:+:$PATH}}" ZDOTDIR={own} BASH_ENV={env_name}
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
        match found {
            Some(path) if Path::new(path) == pinned => None,
            // Anything else can be the text of an alias, and that can hold a secret.
            Some(path) if path.contains('/') && Path::new(path).is_file() => {
                let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
                Some(sanitize_text(&path.to_string_lossy(), 400))
            }
            Some("") => Some("no op".into()),
            Some(_) => Some("an alias or function named op".into()),
            None => Some("an op that it does not name".into()),
        }
    };
    let look = &look;
    let mut lines = vec![];
    std::thread::scope(|scope| {
        let start = |shell| ["-c", "-lc"].map(|form| scope.spawn(move || look(shell, form)));
        let started: Vec<_> = shells.iter().map(|shell| (shell, start(shell))).collect();
        for (shell, both) in started {
            let shell = sanitize_text(&shell.to_string_lossy(), 400);
            let [plain, login] = both.map(|t| t.join().unwrap());
            // The same op in both is said once.
            let login = login.filter(|l| Some(l) != plain.as_ref());
            for (form, what) in [("-c", plain), ("-lc", login)] {
                if let Some(what) = what {
                    lines.push(format!(
                        "{shell} {form} finds {what} instead of the op of this session, so a secret request from there can fail. Look in the startup files of this shell"
                    ));
                }
            }
        }
    });
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_files_keep_the_op_and_the_files_of_the_shell_that_was_asked_for() {
        let temp = tempfile::tempdir().unwrap();
        // Bash expands a dollar in BASH_ENV.
        let root = temp.path().canonicalize().unwrap().join("a $HOME 'b");
        let [pin, own, other, z] = ["pin", "own", "other", "z"].map(|n| root.join(n));
        for dir in [&pin, &own, &other] {
            std::fs::create_dir_all(dir).unwrap();
            slop_testkit::api::write_program(&dir.join("op"), "#!/bin/sh\n", 0o700);
        }
        std::fs::create_dir(&z).unwrap();
        let quoted = |path: &Path| quote(path.to_str().unwrap());
        let first = format!("PATH={}:$PATH\n", quoted(&other));
        let put = |name: &str, text: String| std::fs::write(root.join(name), text).unwrap();
        put(
            ".zshenv",
            format!("{first}export ZDOTDIR=$HOME/z F=first\n"),
        );
        put("z/.zshenv", format!("{first}F=second\n"));
        put(".bash_profile", first.clone());
        put("own\"env", format!("{first}F=bash\n"));
        let start = keep(&root.join("files"), &pin).unwrap() + "exec \"$0\" \"$@\"\n";
        let run = |env: &[(&str, &str)], args: &[&str]| {
            let mut cmd = Command::new("/bin/sh");
            cmd.env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", &root);
            cmd.envs(env.iter().copied())
                .args(["-c", &start])
                .args(args);
            let out = cmd.output().unwrap();
            assert!(
                out.status.success() && out.stderr.is_empty(),
                "{args:?} {out:?}"
            );
            String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
        };
        let say = "echo \"${F-} $(command -v op)\"";
        let with = |file: &str, dir: &Path| format!("{file} {}", dir.join("op").display());
        assert_eq!(run(&[], &["/bin/bash", "-lc", say]), with("", &pin));
        assert_eq!(run(&[], &["/bin/zsh", "-c", say]), with("first", &pin));
        // A shell in a shell reads the folder that the user's file exported.
        let nested = format!("/bin/zsh -c {}", quote(say));
        assert_eq!(run(&[], &["/bin/zsh", "-c", &nested]), with("second", &pin));
        // The caller's own op stays first, also when a file of the user moves it.
        let env = [("BASH_ENV", "$HOME/own\"env")];
        let asked = format!("PATH={}:$PATH exec \"$@\"", quoted(&own));
        for (shell, file) in [("/bin/zsh", "first"), ("/bin/bash", "bash")] {
            let args = ["/bin/sh", "-c", &asked, "sh", shell, "-euc", say];
            assert_eq!(run(&env, &args), with(file, &own));
        }
        // Without a home the value of the user names no file, and nothing is said.
        let args = ["/usr/bin/env", "-u", "HOME", "/bin/bash", "-euc", say];
        assert_eq!(run(&env, &args), with("", &pin));
    }
}
