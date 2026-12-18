use super::*;
use serde_json::{Value, json};
use slop_policy::hooks::{AGY_GUARD, CODEX_GUARD};

fn invalid() -> io::Error {
    io::Error::other("invalid home hook configuration, no changes")
}
fn load(path: &Path) -> io::Result<Value> {
    parents(path.parent().unwrap(), false)?;
    let Some(bytes) = existing(path)? else {
        return Ok(json!({}));
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if !value.is_object() {
        return Err(invalid());
    }
    Ok(value)
}

const OLD_NOTICE: &str = "~/.local/bin/slopmeister-prompt notice";
const NOTICE: &str = "~/.local/bin/slop hook notice";
const NOTICE_SECONDS: u32 = 300;

// Apply the interactive approval timeout only at installation.
pub(super) fn claude(source: &Path) -> io::Result<Vec<u8>> {
    let bytes = read(source, false)?;
    let mut settings: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    rewrite(&mut settings)?;
    Ok(serde_json::to_vec_pretty(&settings)?)
}

pub(super) fn rewrite(settings: &mut Value) -> io::Result<()> {
    let Some(hooks) = settings.get_mut("hooks") else {
        return Ok(());
    };
    for (event, groups) in hooks.as_object_mut().ok_or_else(invalid)? {
        for group in groups.as_array_mut().ok_or_else(invalid)? {
            for hook in group
                .get_mut("hooks")
                .and_then(Value::as_array_mut)
                .ok_or_else(invalid)?
            {
                match hook["command"].as_str() {
                    Some(OLD_NOTICE | NOTICE) if event == "PermissionRequest" => {
                        hook["command"] = json!(NOTICE);
                        hook["timeout"] = json!(NOTICE_SECONDS);
                    }
                    Some(s)
                        if matches!(
                            s,
                            "exec ~/.local/bin/slopmeister-prompt state >/dev/null 2>&1"
                                | "~/.local/bin/slopmeister-prompt state >/dev/null 2>&1; exit 0"
                        ) =>
                    {
                        hook["command"] =
                            json!(s.replace("slopmeister-prompt state", "slop hook state"));
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

fn codex(value: &mut Value, path: &Path) -> io::Result<Vec<(String, String)>> {
    let hooks = value
        .as_object_mut()
        .ok_or_else(invalid)?
        .entry("hooks")
        .or_insert(json!({}))
        .as_object_mut()
        .ok_or_else(invalid)?;
    let mut registrations = Vec::new();
    for (event, native, command, timeout) in [
        ("PreToolUse", "pre_tool_use", CODEX_GUARD, 30),
        (
            "PermissionRequest",
            "permission_request",
            NOTICE,
            NOTICE_SECONDS,
        ),
    ] {
        let groups = hooks
            .entry(event)
            .or_insert(json!([]))
            .as_array_mut()
            .ok_or_else(invalid)?;
        if groups.iter().any(|g| !g["hooks"].is_array()) {
            return Err(invalid());
        }
        let mut wanted = json!({"hooks":[{"type":"command","command":command,"timeout":timeout}]});
        if event == "PreToolUse" {
            wanted["matcher"] = json!("^(apply_patch|Bash)$");
        }
        let ours = |g: &Value| {
            if g.get("matcher") != wanted.get("matcher")
                || g["hooks"].as_array().is_none_or(|h| h.len() != 1)
            {
                return false;
            }
            g["hooks"][0]["command"].as_str().is_some_and(|s| {
                s == command
                    || if event == "PreToolUse" {
                        s.starts_with("~/.local/bin/slopmeister-prompt guard ")
                    } else {
                        s == OLD_NOTICE
                    }
            })
        };
        let position = groups.iter().position(ours).unwrap_or(groups.len());
        groups.retain(|g| !ours(g));
        groups.insert(position, wanted.clone());
        wanted["event_name"] = json!(native);
        wanted["hooks"][0]["async"] = json!(false);
        let digest = slop_core::api::hex::sha256(serde_json::to_vec(&wanted)?);
        registrations.push((
            format!(
                "{}:{native}:{position}:0",
                path.to_str().ok_or_else(invalid)?
            ),
            format!("sha256:{digest}"),
        ));
    }
    Ok(registrations)
}

// Use parser spans so edits leave the user's comments and spelling intact.
fn set(
    text: &mut String,
    mut table: &mut toml::Table,
    path: &[&str],
    key: &str,
    value: toml::Value,
) -> io::Result<()> {
    for name in path {
        table = table
            .entry(*name)
            .or_insert(toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .ok_or_else(invalid)?;
    }
    if key == "trusted_hash"
        && table
            .get("enabled")
            .is_some_and(|v| v.as_bool() != Some(true))
    {
        return Err(io::Error::other("Codex hook disabled, review /hooks"));
    }
    if table.get(key) == Some(&value) {
        return Ok(());
    }
    let doc = toml::de::DeTable::parse(text).map_err(|_| invalid())?;
    let mut parent = None;
    let mut fields = Some(doc.get_ref());
    for name in path {
        parent = fields.and_then(|t| t.get(*name));
        fields = parent.and_then(|v| v.get_ref().as_table());
    }
    if let Some(old) = fields.and_then(|t| t.get(key)) {
        text.replace_range(old.span(), &value.to_string());
    } else if path.is_empty() {
        text.insert_str(0, &format!("{key} = {value}\n"));
    } else {
        let header = match path {
            ["features"] => "features".to_owned(),
            ["hooks", "state", id] => format!("hooks.state.{}", toml::Value::from(*id)),
            _ => return Err(invalid()),
        };
        match parent.map(|v| v.span()) {
            None => text.push_str(&format!("\n[{header}]\n{key} = {value}\n")),
            Some(span) if text[span.clone()].starts_with('{') => {
                let comma = if fields.is_some_and(|t| t.is_empty()) {
                    ""
                } else {
                    ", "
                };
                text.insert_str(span.start + 1, &format!("{key} = {value}{comma}"));
            }
            Some(span) if text[span.clone()].starts_with('[') => {
                let end = text[span.end..]
                    .find('\n')
                    .map_or(text.len(), |i| span.end + i);
                text.insert_str(end, &format!("\n{key} = {value}"));
            }
            _ => text.insert_str(0, &format!("{header}.{key} = {value}\n")),
        }
    }
    table.insert(key.into(), value);
    Ok(())
}

pub(super) fn plan(home: &Path, source: &Path) -> io::Result<Vec<(PathBuf, Snapshot, Vec<u8>)>> {
    let codex_path = home.join(".codex/hooks.json");
    let agy_path = home.join(".gemini/config/hooks.json");
    let config = home.join(".codex/config.toml");
    let codex_before = Snapshot::inspect(&codex_path)?;
    let agy_before = Snapshot::inspect(&agy_path)?;
    let config_before = Snapshot::inspect(&config)?;
    let mut codex_hooks = load(&codex_path)?;
    let mut agy = load(&agy_path)?;
    if agy.as_object().unwrap().values().any(|v| !v.is_object()) {
        return Err(invalid());
    }
    agy["slopmeister-guard"] = json!({"PreToolUse":[{"matcher":"run_command","hooks":[{"type":"command","command":AGY_GUARD,"timeout":10}]}]});
    let registration = codex(&mut codex_hooks, &codex_path)?;
    let bytes = settings(&config, source, registration)?;
    Ok(vec![
        (agy_path, agy_before, serde_json::to_vec_pretty(&agy)?),
        (
            codex_path,
            codex_before,
            serde_json::to_vec_pretty(&codex_hooks)?,
        ),
        (config, config_before, bytes),
    ])
}

pub(super) fn settings(
    config: &Path,
    source: &Path,
    registrations: Vec<(String, String)>,
) -> io::Result<Vec<u8>> {
    parents(config.parent().unwrap(), false)?;
    let mut text =
        String::from_utf8(existing(config)?.unwrap_or_default()).map_err(|_| invalid())?;
    let mut settings: toml::Table = toml::from_str(&text).map_err(|_| invalid())?;
    let template: toml::Table =
        toml::from_str(std::str::from_utf8(&read(source, false)?).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
    for (name, value) in template {
        if name == "features" {
            let features = value.as_table().ok_or_else(invalid)?;
            for (key, flag) in features {
                if key != "memories" {
                    return Err(invalid());
                }
                set(&mut text, &mut settings, &["features"], key, flag.clone())?;
            }
        } else {
            if !matches!(
                name.as_str(),
                "model_context_window"
                    | "model_auto_compact_token_limit"
                    | "model_post_turn_compact_threshold_percent"
            ) {
                return Err(invalid());
            }
            set(&mut text, &mut settings, &[], &name, value)?;
        }
    }
    for (key, digest) in registrations {
        set(
            &mut text,
            &mut settings,
            &["hooks", "state", &key],
            "trusted_hash",
            digest.into(),
        )?;
    }
    if toml::from_str::<toml::Table>(&text).map_err(|_| invalid())? != settings {
        return Err(invalid());
    }
    Ok(text.into_bytes())
}

#[test]
fn registrations_preserve_others_and_their_trust() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let source = home.join("source");
    atomic(&source, b"[features]\nmemories=false", None).unwrap();
    let config = home.join(".codex/config.toml");
    atomic(
        &config,
        b"# my notes\nmodel = 'custom'  # chosen after testing\n[hooks.state.other]\ntrusted_hash='kept'\n[features] # local\nother=true",
        None,
    )
    .unwrap();
    let pinned = json!({"hooks":[{"command":"/pinned/slop hook guard"}]});
    let hooks = home.join(".codex/hooks.json");
    atomic(
        &hooks,
        &serde_json::to_vec(&json!({"hooks":{"PreToolUse":[pinned]}})).unwrap(),
        None,
    )
    .unwrap();
    let agy = home.join(".gemini/config/hooks.json");
    atomic(&agy, br#"{"other":{"keep":true}}"#, None).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&hooks, fs::Permissions::from_mode(0o644)).unwrap();
    let first = plan(&home, &source).unwrap();
    for (file, _, bytes) in &first {
        atomic(file, bytes, existing(file).unwrap().as_deref()).unwrap();
    }
    assert_eq!(hooks.metadata().unwrap().mode() & 0o777, 0o644);
    let output = |(path, _, bytes)| (path, bytes);
    assert!(
        plan(&home, &source)
            .unwrap()
            .into_iter()
            .map(output)
            .eq(first.into_iter().map(output))
    );
    let saved = fs::read_to_string(&config).unwrap();
    assert!(saved.contains("# my notes\nmodel = 'custom'  # chosen after testing\n"));
    assert!(saved.contains("[features] # local\n"));
    let settings = crate::render::table(&config).unwrap();
    assert_eq!(
        settings["hooks"]["state"]["other"]["trusted_hash"].as_str(),
        Some("kept")
    );
    assert_eq!(settings["features"]["other"].as_bool(), Some(true));
    assert_eq!(load(&hooks).unwrap()["hooks"]["PreToolUse"][0], pinned);
    assert_eq!(load(&agy).unwrap()["other"]["keep"], true);
    let key = format!("{}:pre_tool_use:1:0", hooks.display());
    assert!(
        settings["hooks"]["state"][&key]["trusted_hash"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );

    let mut disabled = settings;
    disabled["hooks"]["state"][&key]
        .as_table_mut()
        .unwrap()
        .insert("enabled".into(), false.into());
    let bytes = toml::to_string(&disabled).unwrap();
    fs::write(&config, &bytes).unwrap();
    assert!(
        plan(&home, &source)
            .unwrap_err()
            .to_string()
            .contains("disabled")
    );
    assert_eq!(fs::read_to_string(&config).unwrap(), bytes);
}

#[test]
fn notice_budget_changes_only_on_install() {
    let stage = tempfile::tempdir().unwrap();
    let root = crate::render::test_dist(&stage.path().canonicalize().unwrap());
    let source = root.join("claude/settings.json");
    let original = read(&source, false).unwrap();
    let raw: Value = serde_json::from_slice(&original).unwrap();
    let notice = &raw["hooks"]["PermissionRequest"][0]["hooks"][0];
    assert_eq!(notice["command"], NOTICE);
    assert_eq!(notice["timeout"], 10);
    assert!(!raw["hooks"].to_string().contains("slopmeister-prompt"));
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let codex = home.join(".codex/hooks.json");
    let previous = json!({"hooks":[{"type":"command","command":OLD_NOTICE,"timeout":10}]});
    let mut legacy = json!({"hooks":{"PermissionRequest":[previous]}});
    rewrite(&mut legacy).unwrap();
    let keep = json!({"hooks":[{"type":"command","command":"other"}]});
    let start = json!({"hooks":{"PermissionRequest":[previous,keep,previous]}});
    atomic(&codex, &serde_json::to_vec(&start).unwrap(), None).unwrap();
    install(&home, &root.canonicalize().unwrap(), false, None, None).unwrap();
    let claude = load(&home.join(".claude/settings.json")).unwrap();
    let installed = load(&codex).unwrap();
    for client in [&claude, &installed, &legacy] {
        let hook = &client["hooks"]["PermissionRequest"][0]["hooks"][0];
        assert_eq!(hook["command"], NOTICE);
        assert_eq!(hook["timeout"], 300);
    }
    assert_eq!(installed["hooks"]["PermissionRequest"][1], keep);
    assert_eq!(
        installed["hooks"]["PermissionRequest"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(!claude.to_string().contains("slopmeister-prompt"));
    assert_eq!(read(&source, false).unwrap(), original);
}
