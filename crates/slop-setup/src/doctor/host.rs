use super::{probe, read};
use serde_json::Value;
use slop_core::{names, paths::Paths};
use std::{fs, os::unix::fs::MetadataExt, path::Path, time::Duration};

pub(super) fn row(name: &str, ok: bool, fix: &str) -> String {
    if ok {
        format!("{name}: ok")
    } else {
        format!("{name}: problem, {fix}")
    }
}

pub(super) fn drive_mirror(home: &Path) -> bool {
    children(&home.join("Library/CloudStorage")).any(|p| {
        p.is_dir()
            && p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("GoogleDrive-")
    })
}

fn login_timeout(id: &str) -> Duration {
    Duration::from_secs(if id == "glab" { 15 } else { 5 })
}

fn claude_config(dir: Option<&std::ffi::OsStr>) -> &'static str {
    if dir.is_some_and(|s| !s.is_empty()) {
        "CLAUDE_CONFIG_DIR"
    } else {
        "~/.claude"
    }
}

pub(super) fn login(home: &Path, id: &str, required: bool, installed: bool) -> String {
    let optional = "optional, sign in to enable this feature";
    let failure = if required {
        "problem, check login"
    } else {
        optional
    };
    let status = if !installed {
        if required {
            "unknown, install the client first"
        } else {
            optional
        }
    } else if id == "opencode" {
        if json(&home.join(".config/opencode/opencode.json")).is_object() {
            "ok"
        } else {
            failure
        }
    } else if id == "google-drive" {
        if drive_mirror(home) { "ok" } else { failure }
    } else {
        let binary = home.join(".local/bin/codex");
        let (program, args): (&str, &[&str]) = match id {
            "codex" => (binary.to_str().unwrap_or(""), &["login", "status"]),
            "agy" => (id, &["login", "--status"]),
            "tailscale" => (id, &["status", "--json"]),
            "rclone" => (id, &["listremotes"]),
            _ => (id, &["auth", "status"]),
        };
        let result = slop_core::process::run(
            std::process::Command::new(program).args(args),
            login_timeout(id),
            1024 * 1024,
        );
        match result {
            Err(_) => "unknown, check client",
            Ok(output) if output.code == 124 => "unknown, client timed out",
            Ok(output) => {
                let data = serde_json::from_slice::<Value>(&output.stdout).unwrap_or_default();
                match id {
                    "gh" | "glab" if slop_spine::gate::service_login(id, &output) => "ok",
                    "claude" if data["loggedIn"] == false => {
                        let source =
                            claude_config(std::env::var_os("CLAUDE_CONFIG_DIR").as_deref());
                        return format!("login:claude: {failure} (checked {source})");
                    }
                    "claude" if data["loggedIn"] != true || output.code != 0 => {
                        "unknown, check Claude account"
                    }
                    _ if output.code != 0 => failure,
                    "tailscale" if data["BackendState"] != "Running" => failure,
                    "rclone"
                        if !String::from_utf8_lossy(&output.stdout).lines().any(|s| {
                            s.trim().ends_with(':') && (!required || s.trim() == "drive:")
                        }) =>
                    {
                        failure
                    }
                    _ => "ok",
                }
            }
        }
    };
    format!("login:{id}: {status}")
}

fn children(dir: &Path) -> impl Iterator<Item = std::path::PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}
fn json(path: &Path) -> Value {
    read(path, false)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn orca() -> [String; 2] {
    let cli = std::env::var("PLOT_SESSION_ORCA").unwrap_or_else(|_| super::bots::CLI.into());
    let ask = |args: &[&str]| {
        probe(&cli, args)
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .filter(|v| v["ok"] == true)
            .map(|v| v["result"].clone())
            .unwrap_or_default()
    };
    let status = ask(&["status", "--json"]);
    let up = status["app"]["running"] == true && status["runtime"]["reachable"] == true;
    let hooks = if up {
        ask(&["agent", "hooks", "status", "--json"])
    } else {
        Value::Null
    };
    let ok = hooks["enabled"] == true
        && ["claude", "codex"].iter().all(|agent| {
            hooks["statuses"].as_array().is_some_and(|v| {
                v.iter().any(|s| {
                    s["agent"] == *agent
                        && s["state"] == "installed"
                        && s["managedHooksPresent"] == true
                })
            })
        });
    [
        row(
            "orca:runtime",
            up,
            if cli.contains('/') && !Path::new(&cli).exists() {
                "install Orca from onorca.dev"
            } else {
                "start Orca"
            },
        ),
        if hooks["enabled"].is_boolean() {
            row("orca:hooks", ok, "check agent status hooks")
        } else {
            "orca:hooks: unknown, check Orca".into()
        },
    ]
}

fn private_files(home: &Path) -> bool {
    let dir = home.join(".config/slopmeister/op");
    let uid = rustix::process::getuid().as_raw();
    match dir.symlink_metadata() {
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        Ok(m) => {
            m.is_dir()
                && m.uid() == uid
                && m.mode() & 0o777 == 0o700
                && [
                    "tier-one.token",
                    "tier-two.token",
                    "tiers.json",
                    "home-assistant.json",
                ]
                .iter()
                .all(|f| {
                    dir.join(f).symlink_metadata().is_ok_and(|m| {
                        m.is_file() && m.uid() == uid && m.mode() & 0o077 == 0 && m.len() > 0
                    })
                })
        }
    }
}

fn codex_memory(dir: &Path) -> bool {
    children(dir).any(|p| {
        let name = p.file_name().unwrap().to_string_lossy();
        if !name.starts_with("memories") {
            return false;
        }
        // Codex creates its database even when memories are disabled.
        if p.symlink_metadata().is_ok_and(|m| m.is_file())
            && name.rsplit_once(".sqlite").is_some_and(|(_, ext)| {
                matches!(
                    ext.strip_prefix('3').unwrap_or(ext),
                    "" | "-shm" | "-wal" | "-journal"
                )
            })
        {
            return false;
        }
        p.is_file() || children(&p).next().is_some()
    })
}

// Any sign of a 1Password setup keeps its checks strict.
pub(super) fn uses_secrets(home: &Path, config: &slop_core::config::Config) -> bool {
    ["onepassword", "home_assistant", "service_actions"]
        .iter()
        .any(|f| {
            config
                .get(&format!("features.{f}"))
                .and_then(|v| v.as_bool())
                == Some(true)
        })
        || ["op", "access"]
            .iter()
            .any(|dir| !super::missing(&home.join(".config/slopmeister").join(dir)))
}

// Debian and Ubuntu have a Scheme compiler with this name.
fn second_name(home: &Path) -> String {
    let ours = home.join(".local/bin/ikarus").canonicalize().ok();
    let ours = ours.filter(|file| {
        home.join(".local/share/slop/current/slop")
            .canonicalize()
            .is_ok_and(|release| release == *file)
    });
    let first = super::on_path("ikarus").into_iter().next();
    match (ours, first) {
        (Some(ours), Some(first)) if first.canonicalize().is_ok_and(|file| file == ours) => {
            "command:ikarus: ok".into()
        }
        (ours, Some(first)) => format!(
            "command:ikarus: problem, {} is another program and comes first in PATH, use slop{}",
            first.display().to_string().escape_default(),
            ours.map_or("", |_| " or put ~/.local/bin before it")
        ),
        (Some(_), None) => "command:ikarus: problem, add ~/.local/bin to PATH".into(),
        (None, None) => "command:ikarus: problem, run slop install".into(),
    }
}

pub(super) fn rows(home: &Path, secrets: bool) -> Vec<String> {
    let mut rows = orca().to_vec();
    let config = home.join(".config");
    let [old, new] = names::NAMES.map(|name| config.join(name));
    if !super::missing(&old) && !super::missing(&new) {
        rows.push(
            "settings: problem, both folders exist, ~/.config/ikarus counts and ~/.config/slop is not read"
                .into(),
        );
    }
    // Only the plot knows which of these tools its scripts need.
    for tool in ["cargo", "rustc", "node", "npm", "flock", "GNU tar"] {
        let available = if tool == "GNU tar" {
            probe("tar", &["--version"]).is_some_and(|v| v.starts_with(b"tar (GNU tar)"))
        } else {
            slop_spine::gate::program(tool).is_some()
        };
        let status = if available {
            "ok"
        } else {
            "missing from PATH, only some projects need it"
        };
        rows.push(format!("gate:{tool}: {status}"));
    }
    rows.push(row(
        "checkout",
        // Every installed hook calls the second path.
        home.join(".local/share/slop/current/slop").is_file()
            && home.join(".local/bin/slop").is_file(),
        "follow First install in docs/releases.md",
    ));
    rows.push(second_name(home));
    rows.push(row(
        "op:tokens",
        private_files(home),
        "check owner and private modes",
    ));
    let meter = [
        "Library/Application Support/orca/plugins",
        ".config/orca/plugins",
    ]
    .map(|p| home.join(p).join("ellebam.context-meter"));
    rows.push(if meter.iter().any(|p| p.exists()) {
        row(
            "context-meter",
            meter
                .iter()
                .any(|p| children(p).any(|v| v.join("src/reader.mjs").is_file()))
                && super::executable("node"),
            "check plugin reader and node",
        )
    } else {
        "context-meter: optional".into()
    });
    let claude = children(&home.join(".claude/projects"))
        .any(|p| children(&p.join("memory")).any(|m| m.is_file()));
    let codex = codex_memory(&home.join(".codex"));
    for (name, found) in [("memory:claude", claude), ("memory:codex", codex)] {
        rows.push(row(name, !found, "review remaining local memory"));
    }
    let settings = json(&home.join(".claude/settings.json"));
    let config = crate::render::table(&home.join(".codex/config.toml")).ok();
    let flags = config
        .as_ref()
        .and_then(|v| v.get("hooks"))
        .and_then(|v| v.get("state"))
        .and_then(|v| v.as_table());
    rows.push(
        if flags.is_some_and(|s| s.keys().any(|k| k.split(':').next().unwrap().contains('@'))) {
            "codex:plugin-hooks: unknown, verify approved hooks in Codex"
        } else if config.is_none() && home.join(".codex/config.toml").exists() {
            "codex:plugin-hooks: unknown, check config.toml"
        } else {
            "codex:plugin-hooks: ok"
        }
        .into(),
    );
    rows.push(
        if flags.is_some_and(|s| {
            s.iter().any(|(k, v)| {
                k.contains("slop") && v.get("enabled").and_then(|v| v.as_bool()) == Some(false)
            })
        }) {
            "session-permissions: problem, re-enable managed hooks"
        } else if settings["permissions"].is_object() && config.is_some() {
            "session-permissions: ok"
        } else {
            "session-permissions: unknown, check client settings"
        }
        .into(),
    );
    let mac = cfg!(target_os = "macos");
    rows.push(row(
        "sleep-guard",
        Path::new(if mac {
            "/usr/bin/caffeinate"
        } else {
            "/usr/bin/systemd-inhibit"
        })
        .is_file(),
        "restore sleep guard",
    ));
    let curl = Path::new("/usr/bin/curl").is_file();
    let op = ["/usr/bin/op", "/usr/local/bin/op", "/opt/homebrew/bin/op"]
        .iter()
        .any(|p| Path::new(p).is_file());
    rows.push(if !curl || op || secrets {
        row(
            "service-actions",
            curl && op,
            if curl {
                "install the 1Password CLI as a system package"
            } else {
                "install curl as a system package"
            },
        )
    } else {
        "service-actions: optional".into()
    });
    rows.push(
        match probe("df", &["-Pk", home.to_str().unwrap_or("")]).and_then(|b| {
            String::from_utf8_lossy(&b)
                .lines()
                .last()?
                .split_whitespace()
                .nth(3)?
                .parse::<u64>()
                .ok()
        }) {
            Some(k) => row(
                "disk",
                k >= 50_000_000_000_u64.div_ceil(1024),
                "free space on home volume",
            ),
            None => "disk: unknown, check home volume".into(),
        },
    );
    if mac {
        let power = probe("pmset", &["-g", "custom"]).and_then(|b| {
            String::from_utf8_lossy(&b)
                .split_once("AC Power:")?
                .1
                .lines()
                .find(|line| line.split_whitespace().next() == Some("sleep"))?
                .split_whitespace()
                .nth(1)
                .map(str::to_owned)
        });
        rows.push(power.map_or_else(
            || "power:sleep: unknown, check pmset".into(),
            |p| row("power:sleep", p == "0", "check AC sleep settings"),
        ));
        rows.push(
            if Paths::new(home).is_ok_and(|p| p.config().join("grove.toml").exists()) {
                "holodeck: unknown, check Mac settings"
            } else {
                "holodeck: optional"
            }
            .into(),
        );
    }
    rows
}

#[test]
fn codex_memory_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("memories")).unwrap();
    for suffix in ["", "-shm", "-wal", "-journal"] {
        fs::write(root.join(format!("memories_1.sqlite{suffix}")), "db").unwrap();
    }
    assert!(!codex_memory(root));
    for name in ["memories_1.sqlite.md", "memories/entry", "memories_v2"] {
        fs::write(root.join(name), "note").unwrap();
        assert!(codex_memory(root));
        fs::remove_file(root.join(name)).unwrap();
    }
    let path = root.join("memories_2.sqlite");
    std::os::unix::fs::symlink("memories_1.sqlite", &path).unwrap();
    assert!(codex_memory(root));
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    fs::write(path.join("note"), "note").unwrap();
    assert!(codex_memory(root));
}

#[test]
fn claude_config_diagnostic() {
    assert_eq!(claude_config(None), "~/.claude");
    assert_eq!(claude_config(Some("".as_ref())), "~/.claude");
    assert_eq!(claude_config(Some("/other".as_ref())), "CLAUDE_CONFIG_DIR");
}

#[test]
fn glab_login_timeout() {
    assert_eq!(login_timeout("glab"), Duration::from_secs(15));
    assert_eq!(login_timeout("gh"), Duration::from_secs(5));
}
