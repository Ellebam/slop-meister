use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Permissions {
    deny: Vec<String>,
    allow: Vec<String>,
    #[serde(rename = "additionalDirectories")]
    dirs: [String; 2],
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(rename = "autoCompactWindow")]
    window: Value,
    attribution: Value,
    permissions: Permissions,
    hooks: Hooks,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Hooks {
    #[serde(rename = "SessionStart")]
    compact: Vec<Start>,
    #[serde(rename = "UserPromptSubmit")]
    watch: Vec<Watch>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Start {
    matcher: String,
    hooks: Vec<Action>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Watch {
    hooks: Vec<Action>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Action {
    r#type: String,
    command: String,
}

fn settings(claude: &Value, policy: &slop_policy::rules::Policy) -> io::Result<Settings> {
    let permissions = &claude["permissions"];
    let mut deny: Vec<String> = serde_json::from_value(permissions["deny"].clone())?;
    deny.retain(|rule| {
        !rule.starts_with("Bash(glab api --method GET ")
            && !rule.starts_with("Bash(glab api -X GET ")
    });
    deny.extend(policy.bot_guards().map(|p| format!("Bash({p})")));
    let mut allow: Vec<String> = serde_json::from_value(permissions["allow"].clone())?;
    let checkout = "$HOME/.slopmeister/checkout";
    for cmd in ["plot-session", "slot:up", "slot:down", "workspace:remove"] {
        allow.push(format!("Bash(task --dir {checkout} {cmd} -- *)"));
    }
    allow.push(format!(
        "Bash({checkout}/bin/slopmeister workspace-remove *)"
    ));
    for cmd in [
        "slopmeister-vault commit",
        "slopmeister-vault adopt",
        "vaultgit status --porcelain --untracked-files=all --",
    ] {
        allow.push(format!("Bash($HOME/.vault-git/bin/{cmd} *)"));
    }
    let housekeeping = |verb: &str| Action {
        r#type: "command".into(),
        command: format!("~/.claude/bot-housekeeping-hook.sh {verb}"),
    };
    let mut compact = vec![];
    for handler in claude["hooks"]["SessionStart"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if handler["matcher"] != "compact" {
            continue;
        }
        let mut hooks = vec![];
        for h in handler["hooks"].as_array().into_iter().flatten() {
            let command = h["command"]
                .as_str()
                .ok_or_else(|| io::Error::other("invalid compact hook"))?;
            hooks.push(Action {
                r#type: "command".into(),
                command: command.into(),
            });
        }
        hooks.push(housekeeping("compact"));
        compact.push(Start {
            matcher: "compact".into(),
            hooks,
        });
    }
    Ok(Settings {
        window: claude["autoCompactWindow"].clone(),
        attribution: claude["attribution"].clone(),
        permissions: Permissions {
            deny,
            allow,
            dirs: ["$HOME/.slopmeister/vault".into(), checkout.into()],
        },
        hooks: Hooks {
            compact,
            watch: vec![Watch {
                hooks: vec![housekeeping("watch")],
            }],
        },
    })
}

pub(super) fn render(
    plots: &Path,
    specs: &BTreeMap<String, toml::Table>,
    out: &mut Output,
) -> io::Result<()> {
    let dir = plots.join("home/orca/bots");
    let mut reads = BTreeMap::new();
    if dir.is_dir() {
        let shared = fs::read_to_string(dir.join("bot.md"))?;
        let mut paths = fs::read_dir(&dir)?
            .map(|e| e.map(|e| e.path()))
            .collect::<io::Result<Vec<_>>>()?;
        paths.sort();
        for path in paths {
            if path.extension().is_none_or(|e| e != "md") || path.ends_with("bot.md") {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| io::Error::other("invalid bot name"))?;
            let text = fs::read_to_string(&path)?;
            let invalid = || io::Error::other(format!("{}: invalid job", path.display()));
            let (header, body) = text
                .strip_prefix("+++\n")
                .and_then(|s| s.split_once("\n+++\n\n"))
                .ok_or_else(invalid)?;
            let data: toml::Table = toml::from_str(header).map_err(|_| invalid())?;
            for plot in data
                .get("plots")
                .and_then(|v| v.as_array())
                .ok_or_else(invalid)?
            {
                let spec = specs
                    .get(plot.as_str().ok_or_else(invalid)?)
                    .ok_or_else(invalid)?;
                let actions = spec
                    .get("target")
                    .and_then(|t| t.get("service_actions"))
                    .and_then(|v| v.as_array());
                for action in actions.into_iter().flatten() {
                    let id = action
                        .as_str()
                        .filter(|s| safe_name(s))
                        .ok_or_else(invalid)?;
                    if !id.ends_with("-write") {
                        let list = reads.entry(name.to_string()).or_insert_with(Vec::new);
                        if !list.contains(&id) {
                            list.push(id);
                        }
                    }
                }
            }
            out.add(
                &format!("orca/bots/{name}/SOUL.md"),
                format!("{body}\n{shared}"),
            )?;
            out.record("bot", &format!("{name}/SOUL.md"), "home");
        }
    }
    let Some((bytes, _)) = out.files.get(Path::new("claude/settings.json")) else {
        return Ok(());
    };
    let claude: Value = serde_json::from_slice(bytes)?;
    let source = fs::read_to_string(plots.with_file_name("src").join("permissions.toml"))?;
    let policy = slop_policy::rules::parse(&source)
        .map_err(|_| io::Error::other("invalid permission source"))?;
    let mut add = |name: &str, s: &Settings| -> io::Result<()> {
        out.add(
            &format!("claude/bots/{name}"),
            serde_json::to_string_pretty(s)? + "\n",
        )?;
        out.record("settings", name, "home");
        Ok(())
    };
    let base = settings(&claude, &policy)?;
    add("bot-settings.json.tmpl", &base)?;
    for (name, actions) in reads {
        if !safe_name(&name) {
            return Err(io::Error::other("unsafe bot permission path"));
        }
        let mut s = settings(&claude, &policy)?;
        if plots
            .with_file_name("slopmeister")
            .join("render/bots.py")
            .is_file()
        {
            legacy_rules(&mut s, &name, actions);
        } else {
            protect_profiles(&mut s, &name);
        }
        add(&format!("{name}/settings.json.tmpl"), &s)?;
    }
    Ok(())
}

// Keep the checked-in Python renderer's output until its checkout is retired.
fn legacy_rules(s: &mut Settings, name: &str, actions: Vec<&str>) {
    let root = format!("$HOME/.orca/bots/{name}/.claude/service-actions");
    for id in actions {
        s.permissions
            .allow
            .push(format!("Bash({root}/{id}/entry.py *)"));
    }
    s.permissions.deny.push(format!("Edit(/{root}/**)"));
}

fn protect_profiles(s: &mut Settings, folder: &str) {
    for dir in [".claude/service-actions", ".slop"] {
        s.permissions
            .deny
            .push(format!("Edit(/$HOME/.orca/bots/{folder}/{dir}/**)"));
    }
}

pub(crate) fn for_install(template: &[u8], folder: &str) -> io::Result<String> {
    let mut settings: Settings = serde_json::from_slice(template)?;
    if !safe_name(folder) {
        return Err(io::Error::other("unsafe bot permission path"));
    }
    protect_profiles(&mut settings, folder);
    Ok(serde_json::to_string_pretty(&settings)? + "\n")
}
