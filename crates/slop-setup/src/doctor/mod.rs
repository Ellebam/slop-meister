use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["doctor"],
    flags: &[("cellar", 1)],
}];

pub(crate) mod bots;
mod host;
mod services;
use crate::{api::Module, config, install, quality::read};
use slop_core::{doctor::Status, paths::Paths, process};
use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) fn probe(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let result = process::run(
        std::process::Command::new(program).args(args),
        Duration::from_secs(5),
        2 * 1024 * 1024,
    )
    .ok()?;
    (result.code == 0).then_some(result.stdout)
}

fn git(path: &Path, key: &str) -> io::Result<Option<String>> {
    let result = process::run(
        std::process::Command::new("git")
            .arg("-C")
            .arg(path)
            .args(["config", "--get", key]),
        Duration::from_secs(4),
        8192,
    )?;
    match result.code {
        0 => Ok(Some(
            String::from_utf8_lossy(&result.stdout).trim().to_owned(),
        )),
        1 => Ok(None),
        _ => Err(io::Error::other("git config unavailable")),
    }
}
fn ssh_status(key: &str, home: &Path) -> &'static str {
    let broken = "problem, check SSH signing key";
    if let Some(public) = key.strip_prefix("key::") {
        if public.split_whitespace().count() < 2 {
            return broken;
        }
        return match probe("ssh-add", &["-L"]) {
            Some(keys)
                if String::from_utf8_lossy(&keys).lines().any(|s| {
                    s.split_whitespace()
                        .take(2)
                        .eq(public.split_whitespace().take(2))
                }) =>
            {
                "ok"
            }
            _ if !executable("ssh-add") => "unknown, check SSH agent",
            _ => broken,
        };
    }
    let path = key
        .strip_prefix("~/")
        .map_or_else(|| std::path::PathBuf::from(key), |p| home.join(p));
    let private = if path.extension().is_some_and(|s| s == "pub") {
        path.with_extension("")
    } else {
        path.clone()
    };
    if !executable("ssh-keygen") {
        return "unknown, check ssh-keygen";
    }
    let fingerprint = |file: &Path| -> Option<String> {
        let real = file.canonicalize().ok()?;
        if real.starts_with(home.join(".config/slopmeister/op"))
            || !file.symlink_metadata().ok()?.is_file()
        {
            return None;
        }
        let data = probe("ssh-keygen", &["-l", "-f", real.to_str()?])?;
        Some(
            String::from_utf8_lossy(&data)
                .split_whitespace()
                .nth(1)?
                .to_string(),
        )
    };
    let Some(wanted) = fingerprint(&path) else {
        return broken;
    };
    let agent = probe("ssh-add", &["-l"]).is_some_and(|keys| {
        String::from_utf8_lossy(&keys)
            .lines()
            .any(|s| s.split_whitespace().nth(1) == Some(wanted.as_str()))
    });
    if agent
        || private.symlink_metadata().is_ok_and(|m| {
            m.is_file() && m.uid() == rustix::process::getuid().as_raw() && m.mode() & 0o077 == 0
        }) && fingerprint(&private) == Some(wanted)
    {
        "ok"
    } else {
        broken
    }
}
fn git_rows(path: &Path, home: &Path) -> io::Result<[String; 2]> {
    let identity = if git(path, "user.name")?.is_some_and(|s| !s.is_empty())
        && git(path, "user.email")?.is_some_and(|s| !s.is_empty())
    {
        "ok"
    } else {
        "problem, set user.name and user.email for this checkout"
    };
    let sign = git(path, "commit.gpgsign")?;
    let key = git(path, "user.signingkey")?;
    let signing = match (sign.as_deref(), key.as_deref()) {
        (None, None) => "ok, optional",
        (Some("true"), Some(key)) if !key.is_empty() => {
            match git(path, "gpg.format")?.as_deref().unwrap_or("openpgp") {
                "ssh" => ssh_status(key, home),
                "openpgp" if !executable("gpg") => "unknown, check gpg",
                "openpgp" => {
                    if probe(
                        "gpg",
                        &["--batch", "--no-autostart", "--list-secret-keys", "--", key],
                    )
                    .is_some()
                    {
                        "ok"
                    } else {
                        "problem, check OpenPGP signer"
                    }
                }
                _ => "unknown, check gpg.format",
            }
        }
        _ => "problem, configure commit.gpgsign and user.signingkey",
    };
    Ok([
        format!("git:identity: {identity}"),
        format!("git:signing: {signing}"),
    ])
}

fn declared(paths: &Paths, modules: &[Module]) -> Vec<String> {
    modules
        .iter()
        .flat_map(|m| m.1)
        .map(|check| {
            let message = match (check.run)(paths) {
                Status::Healthy => "ok".to_owned(),
                Status::Disabled => "disabled".to_owned(),
                Status::Problem(fix) => format!("problem, {fix}"),
            };
            format!("{}: {message}", check.name)
        })
        .collect()
}

/// Every program with this name, in the order of the search path.
fn on_path(cmd: &str) -> Vec<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|p| p.join(cmd))
        .filter(|file| {
            file.metadata()
                .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
        })
        .collect()
}

fn executable(cmd: &str) -> bool {
    // The home install links its own wrapper as `op`, which is not the 1Password CLI.
    on_path(cmd)
        .iter()
        .any(|file| cmd != "op" || !file.canonicalize().is_ok_and(|f| f.ends_with("slop")))
}
fn tools(home: &Path, secrets: bool) -> io::Result<Vec<String>> {
    let spec: toml::Table =
        toml::from_str(include_str!("../../../../assets/workstation-tools.toml"))
            .map_err(io::Error::other)?;
    let mut rows = vec![];
    let platform = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    for tool in spec["tool"].as_array().unwrap() {
        if tool
            .get("platforms")
            .and_then(|v| v.as_array())
            .is_some_and(|list| !list.iter().any(|s| s.as_str() == Some(platform)))
        {
            continue;
        }
        if tool.get("check").and_then(|s| s.as_str()) == Some("external") {
            continue;
        }
        let id = tool["id"].as_str().unwrap();
        let commands = tool
            .get("commands")
            .and_then(|v| v.as_array())
            .map(|list| list.iter().filter_map(|s| s.as_str()).collect::<Vec<_>>())
            .unwrap_or_else(|| vec![id]);
        let ok = match id {
            "codex" => home
                .join(".local/bin/codex")
                .metadata()
                .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0),
            // Older packages of Linux distributions cannot run our Node programs.
            "node" => probe("node", &["--version"]).is_some_and(|v| {
                String::from_utf8_lossy(&v)
                    .trim_start_matches('v')
                    .split('.')
                    .next()
                    .and_then(|major| major.parse::<u32>().ok())
                    .is_some_and(|major| major >= 20)
            }),
            "google-drive" => {
                host::drive_mirror(home)
                    || tool
                        .get("macos_app")
                        .and_then(|v| v.as_str())
                        .is_some_and(|app| {
                            Path::new(app)
                                .metadata()
                                .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
                        })
            }
            _ => commands.iter().all(|cmd| executable(cmd)),
        };
        let required = tool.get("required").and_then(|v| v.as_bool()) == Some(true)
            || id == "op" && secrets
            || id == "rclone"
                && ["drive-sync-vault.timer", "slop-drive-cellar.timer"]
                    .iter()
                    .any(|name| home.join(".config/systemd/user").join(name).is_file());
        if let Some(login) = tool.get("login_check").and_then(|v| v.as_str())
            && !login.starts_with("external:")
        {
            rows.push(host::login(home, login, required, ok));
        }
        let install = if platform == "darwin" {
            "install_macos"
        } else {
            "install_linux"
        };
        let status = if ok {
            "ok".into()
        } else if required {
            let mut hint = tool.get(install).and_then(|v| v.as_str()).unwrap_or(id);
            if hint.contains("sudo apt-get") && !executable("apt-get") {
                hint = "use your package manager";
            }
            format!("problem, install this tool: {hint}")
        } else {
            "optional".into()
        };
        rows.push(format!("tool:{id}: {status}"));
    }
    Ok(rows)
}

// A dangling link is a broken setup, not a missing one.
fn missing(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

fn has_context(cellar: &Path) -> bool {
    if cellar.read_dir().is_err() {
        return false;
    }
    cellar.join("CONTEXT.md").is_file()
        || cellar.join("fields").read_dir().is_ok_and(|fields| {
            fields
                .flatten()
                .any(|field| field.path().join("CONTEXT.md").is_file())
        })
}

// The agy guard refuses every command when it cannot read its settings or evaluate one rule,
// and ikarus install refuses symlinked or non-directory settings folders.
fn agy_settings(home: &Path) -> Option<String> {
    use slop_policy::hooks::{AGY_SETTINGS, agy_home_denies};
    for rel in [".gemini", ".gemini/antigravity-cli", ".gemini/config"] {
        match home.join(rel).symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Some(format!(
                    "agy-settings: problem, ~/{rel} is not a real directory, ikarus install refuses it"
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => {
                return Some(format!("agy-settings: problem, cannot inspect ~/{rel}"));
            }
        }
    }
    home.join(AGY_SETTINGS).symlink_metadata().ok()?;
    Some(match agy_home_denies(home) {
        Ok(_) => "agy-settings: ok".into(),
        Err(e) => format!("agy-settings: problem, {e}"),
    })
}

pub(crate) fn run(args: &clap::ArgMatches, modules: &[Module]) -> io::Result<String> {
    let home = config::home()?;
    let paths = Paths::new(&home)?;
    let root = std::env::current_dir()?;
    let config = config::load(&home)?;
    let secrets = host::uses_secrets(&home, &config);
    let mut rows = tools(&home, secrets)?;
    rows.extend(host::rows(&home, secrets));
    rows.push(match install::clean::run(&home, false) {
        Ok(s) if s == "no legacy entries" => "legacy: ok".into(),
        Ok(s) => format!("legacy: review, {s}"),
        Err(_) => "legacy: unknown, check old install paths".into(),
    });
    let serve = config.get("features.serve").and_then(|v| v.as_bool()) == Some(true);
    rows.extend(services::rows(&home, serve));
    rows.extend(git_rows(&root, &home).unwrap_or_else(|_| {
        [
            "git:identity: unknown, check Git".into(),
            "git:signing: unknown, check Git".into(),
        ]
    }));
    let cellar = args
        .get_one::<String>("cellar")
        .map(String::as_str)
        .or_else(|| config.get("paths.cellar")?.as_str())
        .unwrap_or_default();
    rows.push(
        if has_context(Path::new(cellar)) {
            "cellar: ok"
        } else if args.get_one::<String>("cellar").is_none()
            && config.source("paths.cellar") == Some(slop_core::config::Source::Default)
            && std::env::var_os("SLOPMEISTER_VAULT").is_none()
            && missing(Path::new(cellar))
            && missing(&paths.data().join("cellar.git"))
            && missing(&home.join(".slopmeister/vault"))
        {
            "cellar: ok, not configured"
        } else {
            "cellar: problem, check paths.cellar"
        }
        .into(),
    );
    let codex = home.join(".codex/config.toml");
    if codex.try_exists()?
        && let Ok(data) = read(&codex, false)
        && String::from_utf8_lossy(&data).lines().any(|line| {
            line.split_once('=')
                .is_some_and(|(key, _)| key.trim() == "reasoning_effort")
        })
    {
        rows.push("codex: problem, replace reasoning_effort with model_reasoning_effort".into())
    }
    rows.extend(agy_settings(&home));
    rows.push(match crate::onboard::browser(&home, false) {
        Ok(()) => "agent-browser: ok".into(),
        Err(e) if e.to_string().contains("browser:install") => {
            format!("agent-browser: optional, {e}")
        }
        Err(e) => format!("agent-browser: problem, {e}"),
    });
    let source = install::Distribution::resolve(&home, &root, None).ok();
    rows.push(
        match source.as_ref().and_then(|s| s.preview(&home).ok()) {
            Some(diff) if diff == "no changes" => "home-install: ok",
            _ => "home-install: problem, review ikarus install --diff",
        }
        .into(),
    );
    rows.extend(
        source
            .as_ref()
            .and_then(|s| bots::rows(&home, s).ok())
            .unwrap_or_else(|| vec!["bots: unknown, check source inventory and bot homes".into()]),
    );
    rows.extend(declared(&paths, modules));
    Ok(rows.join("\n"))
}

#[test]
fn cellar_accepts_root_or_field_context() {
    let temp = tempfile::tempdir().unwrap();
    let cellar = temp.path().join("cellar");
    assert!(!has_context(&cellar));
    std::fs::create_dir(&cellar).unwrap();
    assert!(!has_context(&cellar));
    let field = cellar.join("fields/example");
    std::fs::create_dir_all(&field).unwrap();
    std::fs::write(cellar.join("fields/CONTEXT.md"), "# Index").unwrap();
    assert!(!has_context(&cellar));
    std::fs::write(field.join("CONTEXT.md"), "# Example").unwrap();
    assert!(has_context(&cellar));
    assert!(has_context(&field));
}

#[test]
fn executes_supplied_checks() {
    use slop_core::doctor::Check;
    static CHECKS: &[Check] = &[Check {
        name: "synthetic",
        run: |_| Status::Problem("repair fixture"),
    }];
    assert_eq!(
        declared(
            &Paths::new(Path::new("/example")).unwrap(),
            &[(&[], CHECKS, &[])]
        ),
        ["synthetic: problem, repair fixture"]
    );
}

#[test]
fn agy_settings_row_names_a_rule_the_guard_cannot_evaluate() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    assert_eq!(agy_settings(home.path()), None);
    let file = home.path().join(slop_policy::hooks::AGY_SETTINGS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    for (rule, row) in [
        ("command(gh api)", "agy-settings: ok"),
        (
            "command(regex:^(?=x)y)",
            "invalid deny rule #1, check its command syntax",
        ),
    ] {
        std::fs::write(&file, format!(r#"{{"permissions":{{"deny":["{rule}"]}}}}"#)).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(agy_settings(home.path()).unwrap().ends_with(row), "{rule}");
    }
}

#[test]
fn agy_settings_row_reports_symlinked_settings_folders_that_install_refuses() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let target = home.join("private-agy");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::create_dir_all(home.join(".gemini")).unwrap();
    let linked = home.join(".gemini/antigravity-cli");
    symlink(&target, &linked).unwrap();

    // Reported even when settings.json is absent.
    let missing = agy_settings(&home).unwrap();
    assert!(
        missing.starts_with("agy-settings: problem,")
            && missing.contains(".gemini/antigravity-cli"),
        "{missing}"
    );

    // Still reported when settings.json inside the linked folder is valid for the guard.
    let file = target.join("settings.json");
    std::fs::write(&file, r#"{"permissions":{"deny":["command(gh api)"]}}"#).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let valid_inside_link = agy_settings(&home).unwrap();
    assert!(
        valid_inside_link.starts_with("agy-settings: problem,")
            && valid_inside_link.contains(".gemini/antigravity-cli"),
        "{valid_inside_link}"
    );

    // Replace antigravity-cli with a real directory and symlink .gemini/config instead.
    std::fs::remove_file(&linked).unwrap();
    std::fs::create_dir_all(&linked).unwrap();
    std::fs::copy(&file, linked.join("settings.json")).unwrap();
    std::fs::set_permissions(
        linked.join("settings.json"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(agy_settings(&home).as_deref(), Some("agy-settings: ok"));
    symlink(&target, home.join(".gemini/config")).unwrap();
    let config_link = agy_settings(&home).unwrap();
    assert!(
        config_link.starts_with("agy-settings: problem,") && config_link.contains(".gemini/config"),
        "{config_link}"
    );
}
