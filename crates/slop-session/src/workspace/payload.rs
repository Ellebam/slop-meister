use super::roles::*;
use crate::clients::quote;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};
pub type Files = BTreeMap<String, (Vec<u8>, u32)>;

fn add(files: &mut Files, name: &str, bytes: impl Into<Vec<u8>>) {
    files.insert(name.into(), (bytes.into(), 0o644));
}

fn copy(root: &Path, from: &Path, prefix: &str, files: &mut Files) -> Result<(), String> {
    let meta = from
        .symlink_metadata()
        .map_err(|_| "missing skill payload")?;
    if from.canonicalize().ok().as_deref() != Some(from) || !from.starts_with(root) {
        return Err("unsafe skill path".into());
    }
    if meta.is_dir() {
        for item in from.read_dir().map_err(|e| e.to_string())? {
            let path = item.map_err(|e| e.to_string())?.path();
            let name = path
                .file_name()
                .unwrap()
                .to_str()
                .ok_or("invalid skill name")?;
            copy(root, &path, &format!("{prefix}/{name}"), files)?;
        }
    } else if meta.is_file() {
        files.insert(
            prefix.into(),
            (super::check::read(from)?, meta.mode() & 0o755),
        );
    } else {
        return Err("invalid skill type".into());
    }
    Ok(())
}

fn shipping(s: &Value) -> &'static str {
    if s["directory"] == true {
        DIRECTORY_SHIPPING
    } else if s["shipping"] != "allow" {
        DENY_SHIPPING
    } else if s["commit"] == "allow" {
        ALLOW_SHIPPING
    } else {
        ORDERED_SHIPPING
    }
}

/// The frozen agreement with only its shipping line changed.
pub(super) fn replace_shipping(text: &str, s: &Value) -> Result<String, String> {
    let line = text
        .lines()
        .find(|l| l.starts_with("Agent shipping permission for this session is "))
        .ok_or("no shipping line in the saved agreement")?;
    Ok(text.replacen(line, shipping(s), 1))
}

/// Codex reads the start of a long agreement only. The rest goes into a file of its own.
pub(super) fn continuation(body: &str) -> Option<String> {
    if body.len() <= 24_000 {
        return None;
    }
    let end = body.floor_char_boundary(23_500);
    let start = body[..end]
        .rfind('\n')
        .filter(|p| *p >= 21_500)
        .map_or(end, |p| p + 1);
    Some(format!("# Agreement (continued)\n{}", &body[start..]))
}

/// How an agreement names who may accept finished work. New ones carry the first text, workers of
/// older programs the second.
const ACCEPTANCE: [&str; 2] = [
    "Autopilot (old name Hypergrowth) acceptance for this plot is ",
    "Hypergrowth acceptance for this plot is ",
];

/// Versions 1.0.0 and 1.1.0 wrote this between the value and the full stop.
const ACCEPTANCE_RULE: &str = ", as the Hypergrowth rule of the plot-session skill defines it";

/// The acceptance that a delivered agreement names. The plot text stands before that line, so the
/// last one counts.
pub(super) fn delivered_acceptance(text: &str) -> Option<&str> {
    let value = |l| {
        ACCEPTANCE
            .iter()
            .find_map(|name| str::strip_prefix(l, *name))
    };
    let named = text.lines().rev().find_map(value)?.strip_suffix('.')?;
    Some(named.strip_suffix(ACCEPTANCE_RULE).unwrap_or(named))
}

fn agreement(mut text: String, s: &Value, plot: &toml::Table) -> Result<String, String> {
    let commit = if s["directory"] == true {
        DIRECTORY_COMMIT
    } else if s["commit"] == "allow" {
        ALLOW_COMMIT
    } else {
        DENY_COMMIT
    };
    let ship = shipping(s);
    let acceptance = crate::plots::acceptance(plot)?;
    text.truncate(text.trim_end_matches('\n').len());
    text.push_str(&format!("\n\n{commit}\n{ship}\nCommit vault notes with ikarus cellar commit, also when this plot denies commits.\n{}{acceptance}.\n{TERMINAL_INPUT}\n", ACCEPTANCE[0]));
    text.push_str(if s["unattended"] == true {
        BYPASS
    } else {
        SINGLE_COMMANDS
    });
    if let Some(name) = s["proof_owner"]["name"].as_str() {
        text.push('\n');
        text.push_str(&PROOF.replace("{name}", name));
    }
    for (key, extra) in [
        ("weekly_update", WEEKLY),
        ("weekly_housekeeping", HOUSEKEEPING),
    ] {
        if s[key] == true {
            text.push('\n');
            text.push_str(extra);
        }
    }
    text.push('\n');
    Ok(text)
}

pub(super) fn agreements(
    dist: &Path,
    s: &Value,
    plot: &toml::Table,
    _home: &Path,
) -> Result<Files, String> {
    let key = s["plot"]
        .as_str()
        .filter(|v| crate::plots::name(v))
        .ok_or("invalid planet")?;
    let read = |file: &str| {
        String::from_utf8(super::check::read(&dist.join(file))?)
            .map_err(|_| String::from("invalid rendered text"))
    };
    let mut names = BTreeSet::new();
    let mut varied = BTreeSet::new();
    let mut aliases = BTreeSet::new();
    let manifest = read("manifest.tsv")?;
    for line in manifest.lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        let name = match fields.as_slice() {
            ["skill", name, _] => *name,
            // The older name of a skill, for Codex only. Claude reads it from the header.
            ["alias", name, _] if crate::plots::name(name) => {
                aliases.insert(*name);
                continue;
            }
            ["target-skill", name, target] if *target == key => {
                let name = name
                    .strip_prefix(&format!("{key}/"))
                    .ok_or("invalid target skill")?;
                varied.insert(name);
                name
            }
            _ => continue,
        };
        if !crate::plots::name(name) {
            return Err("unsafe skill name".into());
        }
        names.insert(name);
    }
    if names.is_empty() {
        return Err("empty skill tree".into());
    }
    let mut files = Files::new();
    for (tool, dir, entry) in [
        ("claude", ".claude", "CLAUDE.md"),
        ("codex", ".agents", "AGENTS.md"),
    ] {
        add(
            &mut files,
            entry,
            agreement(read(&format!("{tool}/plots/{key}.md"))?, s, plot)?,
        );
        for name in &names {
            let mut root = dist.join(tool);
            if varied.contains(name) {
                root = root.join("targets").join(key);
            }
            let src = root.join("skills").join(name);
            if !src.join("SKILL.md").is_file() {
                return Err("incomplete skill".into());
            }
            copy(dist, &src, &format!("{dir}/skills/{name}"), &mut files)?;
        }
        if tool == "codex" {
            for name in aliases.difference(&names) {
                let src = dist.join("codex/skills").join(name);
                copy(dist, &src, &format!("{dir}/skills/{name}"), &mut files)?;
            }
        }
    }
    let body =
        std::str::from_utf8(&files["AGENTS.md"].0).map_err(|_| "invalid agent instructions")?;
    if s["tool"] == "agy" && body.len() > 36_000 {
        return Err("agreement exceeds agy instruction limit".into());
    }
    if let Some(rest) = continuation(body) {
        add(&mut files, ".agents/AGENTS.md", rest);
    }
    Ok(files)
}

pub(crate) fn rules(dist: &Path) -> Result<String, String> {
    let file = dist.join("permissions.toml");
    if file
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(slop_policy::rules::SOURCE.into());
    }
    String::from_utf8(super::read(&file)?).map_err(|_| "invalid workspace permissions".into())
}

fn turn_end(command: &str) -> Value {
    json!({"hooks":[{"type":"command","command":slop_policy::hooks::turn_end(command, false),"timeout":10}]})
}

pub(crate) fn codex_hooks(command: &str) -> Value {
    let guard = slop_policy::hooks::CODEX_GUARD.replace("\"$HOME/.local/bin/slop\"", command);
    json!({"hooks":{"PreToolUse":[{"matcher":"^(apply_patch|Bash)$","hooks":[{"type":"command","command":guard,"timeout":30}]}],"PermissionRequest":[{"hooks":[{"type":"command","command":format!("{command} hook notice"),"timeout":300}]}],"Stop":[turn_end(command)]}})
}

pub fn build(
    dist: &Path,
    binary: &Path,
    ws: &Path,
    s: &Value,
    plot: &toml::Table,
    home: &Path,
) -> Result<Files, String> {
    let read = |file: &str| {
        String::from_utf8(super::check::read(&dist.join(file))?)
            .map_err(|_| String::from("invalid rendered text"))
    };
    let mut files = agreements(dist, s, plot, home)?;
    let mut settings: Value = serde_json::from_str(&read("claude/settings.json")?)
        .map_err(|_| "invalid Claude settings")?;
    let command = quote(binary.to_str().ok_or("invalid release path")?);
    let mut hooks = settings["hooks"].take();
    for groups in hooks
        .as_object_mut()
        .ok_or("missing Claude hooks")?
        .values_mut()
    {
        for group in groups.as_array_mut().ok_or("invalid hook groups")? {
            for hook in group["hooks"].as_array_mut().ok_or("invalid hooks")? {
                if let Some(text) = hook["command"].as_str().map(str::to_owned) {
                    if text.contains("slopmeister-prompt notice")
                        || text.contains("slop hook notice")
                    {
                        hook["timeout"] = json!(300);
                    }
                    hook["command"] = json!(
                        text.replace(
                            "~/.local/bin/slopmeister-prompt",
                            &format!("{command} hook")
                        )
                        .replace("~/.local/bin/slop hook", &format!("{command} hook"))
                    );
                }
            }
        }
    }
    hooks["Stop"]
        .as_array_mut()
        .ok_or("missing Claude stop hooks")?
        .push(turn_end(&command));
    // A merge can replace the project settings. A change of any settings file reads them again.
    // Skills stay out, so a reload of ours still reaches the client while it saves its state.
    let ws_arg = quote(ws.to_str().ok_or("invalid workspace path")?);
    let check = format!("{command} workspace check --verify-only {ws_arg} >/dev/null || exit 2");
    hooks["ConfigChange"] = json!([{"matcher":"user_settings|project_settings|local_settings","hooks":[{"type":"command","command":check,"timeout":30}]}]);
    let native = codex_hooks(&command);
    add(&mut files, ".codex/hooks.json", format!("{native}\n"));
    let mut perms = settings
        .as_object_mut()
        .ok_or("missing settings")?
        .remove("permissions")
        .ok_or("missing permission rules")?;
    let source = rules(dist)?;
    super::permissions::apply(&mut files, &mut perms, ws, binary, home, s, &source)?;
    let mut writable = s["grants"].as_array().ok_or("missing grants")?.clone();
    writable.push(json!(ws.join(".slopmeister-tmp")));
    perms["additionalDirectories"] = json!(writable);
    let deny = perms["deny"].as_array_mut().ok_or("missing deny rules")?;
    deny.push(json!("Edit(~/.local/state/slop/**)"));
    // A worker can switch to Claude without rebuilding its settings. Self-paced /loop needs ScheduleWakeup.
    if matches!(s["run"].as_str(), Some("worker" | "proof")) {
        deny.extend(["ListAgents", "ReadNotifications", "ReportFindings"].map(Value::from));
    }
    let mut excludes = vec![];
    for path in std::iter::once(&json!(ws)).chain(&writable) {
        let dir = path.as_str().ok_or("invalid writable path")?;
        perms["allow"]
            .as_array_mut()
            .ok_or("missing allow rules")?
            .push(json!(format!("Edit(/{dir}/**)")));
        excludes.push(format!("{dir}/**"));
    }
    settings["claudeMdExcludes"] = json!(excludes);
    let mut mode = settings
        .as_object_mut()
        .unwrap()
        .remove("autoMode")
        .unwrap_or(json!({}));
    let name = if s["proof_owner"].is_object() {
        "soft_deny"
    } else {
        "allow"
    };
    if mode[name].is_null() {
        mode[name] = json!(["$defaults"]);
    }
    let rules = mode[name].as_array_mut().ok_or("invalid autoMode rules")?;
    rules.push(json!(if name == "allow" {
        PROOF_OWNER_EXCEPTION
    } else {
        PROOF_SOFT_DENY
    }));
    if s["weekly_housekeeping"] == true {
        rules.push(json!(HOUSEKEEPING_EXCEPTION));
    }
    // Claude ignores this switch in the project file. Workers hardly ever used the account's skills.
    let access = json!({"permissions":perms,"hooks":hooks,"sandbox":{"enabled":false},
        "autoMode":mode,"syncClaudeAiSkills":false});
    settings["hooks"] = json!({"SessionStart":[{"matcher":"resume","hooks":[{"type":"command","command":format!("{command} account stop"),"timeout":60}]}]});
    add(
        &mut files,
        ".claude/access-settings.json",
        format!("{access}\n"),
    );
    add(
        &mut files,
        ".claude/settings.json",
        format!("{settings:#}\n"),
    );
    writable.push(json!(slop_spine::receipt::gate_root(
        home,
        s["task"].as_str().ok_or("missing task")?
    )?));
    let roots = writable
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let mut codex = format!(
        "project_root_markers = [\"AGENTS.md\"]\nproject_doc_fallback_filenames = []\nproject_doc_max_bytes = 65536\n[sandbox_workspace_write]\nwritable_roots = [{roots}]\nexclude_slash_tmp = true\nexclude_tmpdir_env_var = true\n[features]\nomit_skill_descriptions = false\n"
    );
    if let Some(servers) = plot["target"].get("mcp_servers").and_then(|v| v.as_table()) {
        add(
            &mut files,
            ".claude/plot-mcp.json",
            format!("{}\n", json!({"mcpServers":servers})),
        );
        for (name, row) in servers {
            codex.push_str(&format!(
                "\n[mcp_servers.{name}]\ncommand={}\nargs={}\n",
                json!(row["command"]),
                json!(row["args"])
            ));
        }
    }
    super::actions::apply(&mut files, &mut codex, s, binary, home, &source)?;
    if s["tool"] == "agy" {
        let (config, _) = crate::clients::policy::agy(&source, home, ws, s)?;
        files.insert(
            ".agents/agy-settings.json".into(),
            (format!("{config}\n").into_bytes(), 0o400),
        );
    }
    add(&mut files, ".codex/config.toml", codex);
    Ok(files)
}

pub(crate) fn agy_repin(
    dist: &Path,
    binary: &Path,
    ws: &Path,
    s: &Value,
    home: &Path,
) -> Result<Files, String> {
    let source = rules(dist)?;
    let mut files = Files::new();
    super::actions::apply_agy(&mut files, s, binary, home, &source)?;
    let (config, _) = crate::clients::policy::agy(&source, home, ws, s)?;
    files.insert(
        ".agents/agy-settings.json".into(),
        (format!("{config}\n").into_bytes(), 0o400),
    );
    Ok(files)
}

/// The folders of a payload.
fn folders(files: &Files) -> BTreeSet<&Path> {
    let parents = files.keys().filter_map(|name| Path::new(name).parent());
    super::REQUIRED
        .iter()
        .map(Path::new)
        .chain(parents)
        .flat_map(Path::ancestors)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect()
}

/// What `files` reads after `write`. A launch saves it first, so every file it writes is known.
pub(crate) fn rows(files: &Files) -> Value {
    let mut rows = json!({});
    for dir in folders(files) {
        rows[dir.to_string_lossy().as_ref()] = json!([null, 0o755]);
    }
    for (name, (bytes, mode)) in files {
        rows[name] = json!([super::hash(bytes), mode]);
    }
    rows
}

pub fn write(ws: &Path, files: &Files) -> Result<(), String> {
    for root in super::ROOTS {
        if ws.join(root).symlink_metadata().is_ok() {
            return Err("configuration already exists".into());
        }
    }
    let error = |e: std::io::Error| e.to_string();
    for dir in folders(files) {
        let path = ws.join(dir);
        fs::create_dir(&path).map_err(error)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(error)?;
    }
    // A stop leaves a whole file or none, so nobody takes a cut one for work.
    let tmp = ws.join(".slopmeister-tmp");
    crate::launch::pin::ensure(&tmp)?;
    for (name, (bytes, mode)) in files {
        let mut file = tempfile::NamedTempFile::new_in(&tmp).map_err(error)?;
        file.write_all(bytes).map_err(error)?;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(*mode))
            .map_err(error)?;
        file.persist_noclobber(ws.join(name))
            .map_err(|e| error(e.error))?;
    }
    Ok(())
}
