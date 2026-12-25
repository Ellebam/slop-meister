use crate::workspace;
use serde_json::{Value, json};
use slop_core::api::names;
use slop_policy::api::{Client, render};
use std::path::Path;

fn gates(s: &Value) -> Vec<String> {
    if s["directory"] == true || s["commit"] == "allow" && s["shipping"] == "allow" {
        return Vec::new();
    }
    let mut rules: Vec<_> = [
        "slop deliver",
        "*/slop deliver",
        "slop --json deliver",
        "*/slop --json deliver",
    ]
    .into_iter()
    .flat_map(names::both)
    .collect();
    for cmd in [
        "push",
        "commit",
        "merge",
        "rebase",
        "cherry-pick",
        "revert",
        "am",
        "pull",
    ] {
        if cmd == "push" || s["commit"] == "deny" {
            rules.extend([format!("git {cmd}"), format!("git -C * {cmd}")]);
        }
    }
    for tree in [".agents", ".claude"] {
        rules.push(format!("python3 *{tree}/skills/deliver/scripts/deliver.py"));
    }
    rules
        .into_iter()
        .flat_map(|r| [format!("{r} *"), r])
        .collect()
}

fn forms(rule: &str, literal: &[&str]) -> Vec<String> {
    let mut result = vec![String::new()];
    for part in rule.split(' ') {
        let mut words = vec![part.to_owned()];
        if !literal.contains(&part) && !(part.starts_with('*') && part.ends_with('*')) {
            words.push(format!(
                "{}{}{}",
                if part.starts_with('*') { "" } else { "?" },
                part,
                if part.ends_with('*') { "" } else { "?" }
            ));
        }
        result = result
            .into_iter()
            .flat_map(|prefix| {
                words.iter().map(move |w| {
                    if prefix.is_empty() {
                        w.clone()
                    } else {
                        format!("{prefix} {w}")
                    }
                })
            })
            .collect();
    }
    result
}

pub(crate) fn opencode(source: &str, home: &Path, s: &Value) -> Result<String, String> {
    // Preserve insertion order across the JSON round trip. OpenCode applies the last match.
    let bytes = render(Client::OpenCode, source).map_err(|_| "invalid OpenCode policy")?;
    let mut policy: toml::Table =
        serde_json::from_slice(&bytes).map_err(|_| "invalid OpenCode permissions")?;
    let bash = policy
        .get_mut("bash")
        .and_then(toml::Value::as_table_mut)
        .ok_or("missing bash rules")?;
    let mut guarded = toml::Table::new();
    for (key, value) in bash.iter_mut() {
        if s["unattended"] == true && value.as_str() == Some("ask") {
            *value = "allow".into();
        }
        let literal: &[&str] = if key.starts_with("gh api ") && key != "gh api *" {
            &["gh", "--method", "-X", "GET"]
        } else if value.as_str() == Some("deny")
            && [
                "glab api ",
                "glab ci get ",
                "glab pipe get ",
                "glab pipeline get ",
                "gh pr merge ",
                "az repos pr update ",
                "glab mr create ",
            ]
            .iter()
            .any(|prefix| key.starts_with(prefix))
        {
            &[
                "glab",
                "gh",
                "az",
                "get",
                "pr",
                "merge",
                "repos",
                "update",
                "--status",
                "completed",
                "mr",
                "create",
            ]
        } else {
            continue;
        };
        for form in forms(key, literal) {
            guarded.insert(form, value.clone());
        }
    }
    if bash
        .iter()
        .any(|(k, v)| k.starts_with("defaults ") && v.as_str() == Some("deny"))
    {
        let tails = [
            "-g",
            "-g *",
            "?-g?",
            "?-g? *",
            "-globalDomain*",
            "?-globalDomain?*",
            "NSGlobalDomain*",
            "?NSGlobalDomain?*",
            "*.GlobalPreferences*",
        ];
        let progs = [
            "defaults",
            "/usr/bin/defaults",
            "env *defaults",
            "*=* *defaults",
        ];
        let shell_progs = ["defaults", "/usr/bin/defaults", "env *defaults"];
        for action in ["write", "delete"] {
            for tail in tails {
                for prog in progs {
                    guarded.insert(format!("{prog} *{action} {tail}"), "deny".into());
                }
                for prog in shell_progs {
                    let pat = format!("{prog} *{action} {tail}");
                    let suffix = if pat.ends_with('*') { "" } else { "?" };
                    guarded.insert(format!("*sh -c ?{pat}{suffix}"), "deny".into());
                }
            }
        }
    }
    // OpenCode reads `X *` as X with or without arguments. The configuration must fit one environment variable.
    for rule in gates(s).iter().filter(|rule| rule.ends_with(" *")) {
        for form in forms(rule, &[]) {
            guarded.insert(form, "deny".into());
        }
    }
    bash.retain(|key, _| !guarded.contains_key(key));
    bash.extend(guarded.clone());
    let mut external = toml::Table::new();
    for dir in s["grants"].as_array().ok_or("missing grants")? {
        external.insert(
            format!("{}/*", dir.as_str().ok_or("invalid grant")?),
            "allow".into(),
        );
    }
    policy.insert("external_directory".into(), external.into());
    #[derive(serde::Serialize)]
    struct Agent<'a> {
        permission: std::collections::BTreeMap<&'a str, &'a toml::Table>,
    }
    #[derive(serde::Serialize)]
    struct Config<'a> {
        permission: toml::Table,
        agent: std::collections::BTreeMap<&'a str, Agent<'a>>,
        instructions: [std::path::PathBuf; 1],
    }
    let agent = ["build", "plan", "general", "explore"]
        .into_iter()
        .map(|name| {
            (
                name,
                Agent {
                    permission: [("bash", &guarded)].into(),
                },
            )
        })
        .collect();
    let config = serde_json::to_string(&Config {
        permission: policy,
        agent,
        instructions: [home.join(".codex/AGENTS.md")],
    })
    .map_err(|_| "invalid OpenCode configuration")?;
    if config.len() >= 131_000 {
        return Err("OpenCode policy exceeds environment limit".into());
    }
    Ok(config)
}

pub(super) fn check_agy(source: &str, home: &Path) -> Result<(), String> {
    use slop_policy::hooks::{AGY_GUARD, AGY_SETTINGS, agy_home, agy_home_denies};
    let expected = render(Client::Agy, source).map_err(|_| "invalid agy policy")?;
    let policy: Value = serde_json::from_slice(&expected).map_err(|_| "invalid agy policy")?;
    let denies = agy_home_denies(home)?;
    let root = super::confirm::store_root(home, home.join(".gemini/antigravity-cli"))?;
    let settings = workspace::read(&root.join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .ok_or_else(|| format!("~/{AGY_SETTINGS} is not valid JSON, run ikarus install"))?;
    // Install drops a false useG1Credits and adds its own denies, so absent counts as off and extra denies only tighten.
    if settings
        .get("useG1Credits")
        .is_some_and(|value| value != false)
    {
        return Err(format!(
            "~/{AGY_SETTINGS} lets agy spend paid credits, run ikarus install"
        ));
    }
    let missing = policy["permissions"]["deny"]
        .as_array()
        .ok_or("invalid agy policy")?
        .iter()
        .filter(|rule| !rule.as_str().is_some_and(|r| denies.iter().any(|d| d == r)))
        .count();
    if missing > 0 {
        return Err(format!(
            "~/{AGY_SETTINGS} missing required deny rules ({missing}), run ikarus install"
        ));
    }
    let hooks: Value = workspace::read(&home.join(".gemini/config/hooks.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    for (name, hook) in agy_home() {
        if hooks[name] != hook {
            return Err(format!(
                "~/.gemini/config/hooks.json lacks the current {name} hook, run ikarus install"
            ));
        }
    }
    let handler = AGY_GUARD;
    const PROBE: &str = "slopmeister-agy-guard-probe";
    const FAILED: &str = "~/.local/bin/slop hook agy-guard failed its probe, run ikarus install";
    for (rules, decision) in [
        (json!([]), "allow"),
        (json!([format!("command({PROBE})")]), "deny"),
    ] {
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.env("SLOPMEISTER_AGY_DENY",rules.to_string()).args(["-c",&format!("printf '%s' '{{\"toolCall\":{{\"args\":{{\"CommandLine\":\"{PROBE}\"}}}}}}' | ( {handler}\n)")]);
        let result =
            slop_core::api::process::run(&mut cmd, std::time::Duration::from_secs(10), 65536)
                .map_err(|_| FAILED)?;
        let answer: Value = serde_json::from_slice(&result.stdout).map_err(|_| FAILED)?;
        if result.code != 0
            || answer["decision"] != decision
            || decision == "deny" && !answer["reason"].as_str().is_some_and(|s| s.contains(PROBE))
        {
            return Err(FAILED.into());
        }
    }
    Ok(())
}

pub(crate) fn agy(
    source: &str,
    home: &Path,
    ws: &Path,
    s: &Value,
) -> Result<(String, String), String> {
    let bytes = render(Client::Agy, source).map_err(|_| "invalid agy policy")?;
    let mut config: Value =
        serde_json::from_slice(&bytes).map_err(|_| "invalid agy permissions")?;
    if config["toolPermission"] != "always-proceed" || config["enableTerminalSandbox"] != false {
        return Err("wrong agy permission mode".into());
    }
    config["trustedWorkspaces"] = json!([ws]);
    let grants = s["grants"].as_array().ok_or("missing grants")?;
    for dir in grants {
        let root = dir.as_str().ok_or("invalid grant")?;
        config["permissions"]["allow"]
            .as_array_mut()
            .ok_or("missing agy allow list")?
            .extend([
                json!(format!("read_file({root})")),
                json!(format!("write_file({root})")),
            ]);
    }
    let mut roots = vec![
        home.join(".local/state/slop"),
        home.join(".local/state/slopmeister"),
    ];
    let rules = slop_policy::rules::parse(source).map_err(|_| "invalid agy policy")?;
    for path in &rules.private_memory.paths {
        roots.push(
            home.join(
                path.split('/')
                    .skip(1)
                    .take_while(|part| !part.contains('*'))
                    .collect::<std::path::PathBuf>(),
            ),
        );
    }
    for tree in [".agents", ".claude"] {
        for skill in ["ci-rerun", "deliver"] {
            roots.push(ws.join(tree).join("skills").join(skill));
        }
    }
    for tree in [".codex", ".claude"] {
        roots.push(ws.join(tree).join("service-actions"));
    }
    roots.push(ws.join(".agents/agy-settings.json"));
    roots.push(ws.join(".agents/service-actions"));
    roots.push(ws.join(".agents/plugins/slop-service-actions"));
    config["permissions"]["deny"]
        .as_array_mut()
        .ok_or("missing agy deny list")?
        .extend(
            roots
                .iter()
                .map(|root| json!(format!("write_file({})", root.display()))),
        );
    // The guard lifts home terminal-input denies inside bot homes, never session denies. A launched agy session is never a dispatcher, because dispatch supports only Claude and Codex.
    let terminal = rules
        .entries()
        .filter(|(_, rule)| rule.terminal_input)
        .map(|(prefix, _)| prefix.to_owned())
        .collect::<Vec<_>>();
    let denies = gates(s)
        .iter()
        .chain(&terminal)
        .map(|rule| json!(format!("command({rule})")))
        .collect::<Vec<_>>();
    config["permissions"]["deny"]
        .as_array_mut()
        .ok_or("missing agy deny list")?
        .extend(denies.clone());
    Ok((config.to_string(), Value::Array(denies).to_string()))
}

#[test]
fn restricted_clients_gate_delivery_with_and_without_arguments() {
    let rules = gates(&json!({"commit":"allow","shipping":"deny"}));
    for command in [
        "slop deliver",
        "*/slop deliver",
        "slop --json deliver",
        "*/slop --json deliver",
        "ikarus deliver",
        "*/ikarus deliver",
        "ikarus --json deliver",
        "*/ikarus --json deliver",
        "python3 *.agents/skills/deliver/scripts/deliver.py",
    ] {
        assert!(rules.contains(&command.to_string()), "{command}");
        assert!(rules.contains(&format!("{command} *")));
    }
    assert!(gates(&json!({"commit":"allow","shipping":"allow"})).is_empty());
}

#[test]
fn opencode_agent_rules_keep_global_defaults_denies_under_size_limit() {
    let state = json!({
        "unattended": true,
        "directory": false,
        "commit": "deny",
        "shipping": "deny",
        "grants": ["/tmp/vault"]
    });
    let raw = opencode(slop_policy::rules::SOURCE, Path::new("/tmp/home"), &state).unwrap();
    assert!(raw.len() < 131_000, "config len {}", raw.len());
    let cfg: Value = serde_json::from_str(&raw).unwrap();
    let build = cfg["agent"]["build"]["permission"]["bash"]
        .as_object()
        .unwrap();
    for key in [
        "git push *",
        "?git? ?push? *",
        "slop deliver *",
        "*/ikarus? ?--json? ?deliver? *",
        "defaults *write -g *",
        "defaults *write ?NSGlobalDomain?*",
        "env *defaults *write -g *",
        "*=* *defaults *write -g *",
        "/usr/bin/defaults *write -g *",
        "defaults *write *.GlobalPreferences*",
        "/usr/bin/defaults *delete *.GlobalPreferences*",
        "*sh -c ?defaults *write -g *",
        "*sh -c ?env *defaults *write -g *",
        "*sh -c ?/usr/bin/defaults *write *.GlobalPreferences*",
    ] {
        assert_eq!(
            build.get(key).and_then(Value::as_str),
            Some("deny"),
            "{key}"
        );
    }
}

#[test]
fn agy_workers_keep_terminal_input_denied_in_their_session_rules() {
    let s = json!({"commit":"allow","shipping":"allow","grants":[]});
    let (_, denies) = agy(
        slop_policy::rules::SOURCE,
        Path::new("/home/example"),
        Path::new("/work/example"),
        &s,
    )
    .unwrap();
    let denies: Vec<String> = serde_json::from_str(&denies).unwrap();
    assert_eq!(
        denies,
        [
            "command(/usr/bin/orca-ide terminal send)",
            "command(/usr/bin/orca-ide terminal close)",
            "command(/Applications/Orca.app/Contents/Resources/bin/orca terminal send)",
            "command(/Applications/Orca.app/Contents/Resources/bin/orca terminal close)",
        ]
    );
}
