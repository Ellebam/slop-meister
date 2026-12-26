use super::{Policy, binary, quote};
use crate::{launch::Options, workspace};
use serde_json::Value;
use slop_spine::profile::Resolved;
use std::{fs, path::Path};

/// Zsh drops a command whose file pattern matches nothing or whose function has the name of an alias.
/// The old bash of macOS is no help, because the client refuses some commands there.
pub(super) fn newer_bash() -> Option<&'static str> {
    ["/opt/homebrew/bin/bash", "/usr/local/bin/bash"]
        .into_iter()
        .find(|path| Path::new(path).is_file())
}

// Read-only preflight check for an existing pinned op directory before creating anything.
pub(crate) fn check_op_path(
    release: &slop_core::api::release::Digest,
    binary: &Path,
) -> Result<(), String> {
    let dir = workspace::home()?
        .state()
        .join(format!("op-{}", release.as_str()));
    if dir
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    workspace::private(&dir)?;
    let link = dir.join("op");
    if link
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && fs::read_dir(&dir)
            .map_err(|_| "cannot inspect op path")?
            .next()
            .is_none()
    {
        return Ok(());
    }
    if fs::read_link(&link).ok().as_deref() != Some(binary)
        || fs::read_dir(&dir)
            .map_err(|_| "cannot inspect op path")?
            .take(2)
            .count()
            != 1
    {
        return Err("unsafe pinned op directory".into());
    }
    Ok(())
}

// Keep only the op alias on this PATH entry. A release switch must not move it.
// The result is the lines that put it first, also in each new shell.
fn op_path(release: &slop_core::api::release::Digest, binary: &Path) -> Result<String, String> {
    let state = workspace::home()?.state();
    let dir = state.join(format!("op-{}", release.as_str()));
    if dir.to_str().is_none_or(|s| s.contains(':')) {
        return Err("invalid op path".into());
    }
    crate::launch::pin::ensure(&dir)?;
    let link = dir.join("op");
    if let Err(e) = std::os::unix::fs::symlink(binary, &link)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err("cannot pin op".into());
    }
    if fs::read_link(&link).ok().as_deref() != Some(binary)
        || fs::read_dir(&dir)
            .map_err(|_| "cannot inspect op path")?
            .take(2)
            .count()
            != 1
    {
        return Err("unsafe pinned op directory".into());
    }
    super::shells::keep(&state.join(format!("shell-{}", release.as_str())), &dir)
}

/// The first lines of a launch command. They also show which workspace its launch files belong to.
pub(crate) fn enter(ws: &Path) -> String {
    format!("#!/bin/sh\ncd {} || exit 1\n", quote(&ws.to_string_lossy()))
}

pub(crate) fn script(
    o: &Options,
    policy: Policy,
    home: &Path,
    s: &Value,
    settings: &Resolved,
    kickoff: &Path,
    session: &str,
) -> Result<String, String> {
    let ws = Path::new(s["worktree"].as_str().ok_or("missing workspace")?);
    let dispatcher = s["run"] == "dispatcher";
    let tool = o.tool();
    let client = binary(tool, home).ok_or("missing client")?;
    let choice = &settings.roles["worker"];
    let release = slop_core::api::release::Digest::try_from(
        s["release"].as_str().ok_or("missing release")?.to_owned(),
    )?;
    let binary = workspace::home()?.release(&release);
    let op = op_path(&release, &binary)?;
    let slop = binary.to_string_lossy().into_owned();
    let client = client.to_string_lossy().into_owned();
    let mut argv = vec![client.clone()];
    let route = if o.user_wait() && s["unattended"] != true {
        s["manager_run"].as_str().unwrap_or("")
    } else {
        ""
    };
    let mut env = vec![
        format!("SLOPMEISTER_PROMPT_ROUTE={route}"),
        "SLOPMEISTER_SECRET_BROKER=1".to_string(),
    ];
    let mut prompt = "--";
    let path = |p: &str| ws.join(p).to_string_lossy().to_string();
    let unattended = s["unattended"] == true;
    match tool {
        "codex" => {
            let store = std::env::var_os("CODEX_HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| home.join(".codex"));
            env.push(format!("CODEX_HOME={}", store.display()));
            argv.extend([
                "--no-daemon".into(),
                "-C".into(),
                path(""),
                "--model".into(),
                choice.model.clone(),
            ]);
            if unattended {
                argv.push("--dangerously-bypass-approvals-and-sandbox".into());
            } else {
                let sandbox = if cfg!(target_os = "macos") {
                    "sandbox_workspace_write.network_access=true"
                } else {
                    "sandbox_mode=\"danger-full-access\""
                };
                for opt in [
                    "approval_policy=\"on-request\"",
                    "approvals_reviewer=\"auto_review\"",
                    sandbox,
                ] {
                    argv.extend(["-c".into(), opt.into()]);
                }
            }
            for opt in [
                "project_root_markers=[\"AGENTS.md\"]",
                "project_doc_fallback_filenames=[]",
                "project_doc_max_bytes=65536",
                &format!("model_reasoning_effort={:?}", choice.effort),
            ] {
                argv.extend(["-c".into(), opt.into()]);
            }
            if let Policy::Codex(settings) = policy {
                for setting in settings {
                    argv.extend(["-c".into(), setting]);
                }
            }
            let config: toml::Table = fs::read_to_string(ws.join(".codex/config.toml"))
                .map_err(|_| "missing Codex configuration")?
                .parse()
                .map_err(|_| "invalid Codex settings")?;
            if let Some(servers) = config.get("mcp_servers").and_then(|v| v.as_table()) {
                for (key, t) in servers {
                    if t.get("required").and_then(|v| v.as_bool()) == Some(true) {
                        let fields = t
                            .as_table()
                            .ok_or("invalid MCP table")?
                            .iter()
                            .map(|(k, v)| format!("{k}={v}"))
                            .collect::<Vec<_>>()
                            .join(",");
                        argv.extend(["-c".into(), format!("mcp_servers.{key}={{{fields}}}")]);
                    }
                }
            }
        }
        "claude" => {
            if let Policy::Claude(dir) = policy {
                env.push(format!(
                    "CLAUDE_CONFIG_DIR={}",
                    dir.to_str()
                        .ok_or("invalid Claude configuration directory")?
                ));
            }
            env.extend(newer_bash().map(|path| format!("CLAUDE_CODE_SHELL={path}")));
            if dispatcher {
                if !session.is_empty() {
                    argv.push(format!("--remote-control={session}"));
                }
            } else {
                argv.extend([
                    format!("--remote-control={}", o.name),
                    "-n".into(),
                    o.name.clone(),
                    if o.has("resume") {
                        "--resume"
                    } else {
                        "--session-id"
                    }
                    .into(),
                    session.into(),
                    "--strict-mcp-config".into(),
                ]);
                let files = [".claude/service-actions/mcp.json", ".claude/plot-mcp.json"]
                    .into_iter()
                    .filter(|p| ws.join(p).is_file())
                    .map(path)
                    .collect::<Vec<_>>();
                if !files.is_empty() {
                    argv.push("--mcp-config".into());
                    argv.extend(files);
                }
            }
            argv.extend([
                "--append-system-prompt-file".into(),
                path("CLAUDE.md"),
                "--setting-sources".into(),
                "user,project".into(),
                "--settings".into(),
                path(".claude/access-settings.json"),
                "--model".into(),
                choice.model.clone(),
                "--effort".into(),
                choice.effort.clone(),
            ]);
            if unattended {
                argv.push("--dangerously-skip-permissions".into())
            } else {
                argv.extend(["--permission-mode".into(), "auto".into()]);
            }
        }
        "opencode" => {
            let Policy::OpenCode(config) = policy else {
                return Err("missing OpenCode policy".into());
            };
            env.push("OPENCODE_DISABLE_CLAUDE_CODE=1".into());
            env.push(format!("OPENCODE_CONFIG_CONTENT={config}"));
            argv = vec![
                slop.clone(),
                "opencode".into(),
                "start".into(),
                "--model".into(),
                choice.model.clone(),
                super::provider::SESSION.into(),
                session.into(),
                "--".into(),
                client,
                ws.to_string_lossy().into_owned(),
                super::STANDALONE.into(),
            ];
            prompt = "--prompt";
        }
        "agy" => {
            let Policy::Agy(config, denies) = policy else {
                return Err("missing agy policy".into());
            };
            let settings = ws.join(".agents/agy-settings.json");
            let arg = if settings.is_file() {
                settings.to_string_lossy().into_owned()
            } else {
                config
            };
            env.push(format!("SLOPMEISTER_AGY_DENY={denies}"));
            argv.extend([
                "--no-server".into(),
                "--settings".into(),
                arg,
                "--model".into(),
                choice.model.clone(),
            ]);
            prompt = "-i";
        }
        _ => return Err("unsupported client launch".into()),
    }
    argv.extend_from_slice(&o.native);
    if dispatcher {
        if cfg!(target_os = "macos") {
            env.extend(["/usr/bin/caffeinate".into(), "-i".into()]);
        } else {
            env.extend(
                [
                    "/usr/bin/systemd-inhibit",
                    "--what=idle",
                    "--who=Ikarus",
                    "--why=dispatcher at work",
                    "--mode=block",
                ]
                .map(String::from),
            );
        }
    }
    let command = env
        .iter()
        .chain(&argv)
        .map(|a| quote(a))
        .collect::<Vec<_>>()
        .join(" ");
    let enter = enter(ws);
    let ws = quote(&ws.to_string_lossy());
    // On macOS the Claude client ignores TMPDIR for its own scratch folder.
    let scratch = quote(&path(".slopmeister-tmp"));
    let file = quote(&kickoff.to_string_lossy());
    let vault = std::env::var_os("SLOPMEISTER_VAULT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join(".slopmeister/vault"))
        .canonicalize()
        .ok()
        .filter(|p| {
            s["grants"]
                .as_array()
                .is_some_and(|a| a.contains(&serde_json::json!(p)))
        })
        .map_or_else(
            || "unset SLOPMEISTER_VAULT".into(),
            |p| format!("export SLOPMEISTER_VAULT={}", quote(&p.to_string_lossy())),
        );
    let records = quote(&kickoff.parent().unwrap().to_string_lossy());
    let slop = quote(&slop);
    let notice = quote(super::NOTICE);
    Ok(format!(
        "{enter}{vault}\nnotice=''\nPLOT_SESSION_STATE_DIR={records} {slop} __inbox || notice={notice}\ntext=$(cat {file}) || exit 1\n{op}exec env SLOPMEISTER_SESSION_WORKSPACE={ws} TMPDIR={scratch} CLAUDE_CODE_TMPDIR={scratch} {command} {prompt} \"$text$notice\"\n"
    ))
}
