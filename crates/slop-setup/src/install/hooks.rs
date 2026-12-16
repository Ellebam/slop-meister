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

// The renderer must still reproduce the recorded Python registrations.
pub(super) fn claude(source: &Path) -> io::Result<Vec<u8>> {
    let bytes = read(source, false)?;
    let mut settings: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let Some(hooks) = settings.get_mut("hooks") else {
        return Ok(bytes);
    };
    for (event, groups) in hooks.as_object_mut().ok_or_else(invalid)? {
        for group in groups.as_array_mut().ok_or_else(invalid)? {
            for hook in group["hooks"].as_array_mut().ok_or_else(invalid)? {
                match hook["command"].as_str() {
                    Some(OLD_NOTICE) if event == "PermissionRequest" => {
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
    Ok(serde_json::to_vec_pretty(&settings)?)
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
        let digest = Sha256::digest(serde_json::to_vec(&wanted)?);
        registrations.push((
            format!(
                "{}:{native}:{position}:0",
                path.to_str().ok_or_else(invalid)?
            ),
            format!(
                "sha256:{}",
                digest
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            ),
        ));
    }
    Ok(registrations)
}

fn trust(config: &mut toml::Table, key: String, digest: String) -> io::Result<()> {
    let mut at = config;
    for name in ["hooks", "state", &key] {
        at = at
            .entry(name)
            .or_insert(toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .ok_or_else(invalid)?;
    }
    if at.get("enabled").is_some_and(|v| v.as_bool() != Some(true)) {
        return Err(io::Error::other("Codex hook disabled, review /hooks"));
    }
    at.insert("trusted_hash".into(), digest.into());
    Ok(())
}

pub(super) fn plan(home: &Path, source: &Path) -> io::Result<Vec<(PathBuf, Vec<u8>)>> {
    let codex_path = home.join(".codex/hooks.json");
    let agy_path = home.join(".gemini/config/hooks.json");
    let config = home.join(".codex/config.toml");
    let mut codex_hooks = load(&codex_path)?;
    let mut agy = load(&agy_path)?;
    if agy.as_object().unwrap().values().any(|v| !v.is_object()) {
        return Err(invalid());
    }
    agy["slopmeister-guard"] = json!({"PreToolUse":[{"matcher":"run_command","hooks":[{"type":"command","command":AGY_GUARD,"timeout":10}]}]});
    let registration = codex(&mut codex_hooks, &codex_path)?;
    let bytes = settings(&config, source, registration)?;
    Ok(vec![
        (agy_path, serde_json::to_vec_pretty(&agy)?),
        (codex_path, serde_json::to_vec_pretty(&codex_hooks)?),
        (config, bytes),
    ])
}

pub(super) fn settings(
    config: &Path,
    source: &Path,
    registrations: Vec<(String, String)>,
) -> io::Result<Vec<u8>> {
    parents(config.parent().unwrap(), false)?;
    let mut settings = match existing(config)? {
        Some(data) => {
            toml::from_str::<toml::Table>(std::str::from_utf8(&data).map_err(|_| invalid())?)
                .map_err(|_| invalid())?
        }
        None => toml::Table::new(),
    };
    let original = settings.clone();
    let template: toml::Table =
        toml::from_str(std::str::from_utf8(&read(source, false)?).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
    for (name, value) in template {
        if name == "features" {
            let table = settings
                .entry(name)
                .or_insert(toml::Value::Table(toml::Table::new()))
                .as_table_mut()
                .ok_or_else(invalid)?;
            let features = value.as_table().ok_or_else(invalid)?;
            if features.keys().any(|k| k != "memories") {
                return Err(invalid());
            }
            table.extend(features.clone());
        } else {
            if !matches!(
                name.as_str(),
                "model_context_window"
                    | "model_auto_compact_token_limit"
                    | "model_post_turn_compact_threshold_percent"
            ) {
                return Err(invalid());
            }
            settings.insert(name, value);
        }
    }
    for (key, digest) in registrations {
        trust(&mut settings, key, digest)?;
    }
    if original == settings {
        read(config, false)
    } else {
        Ok(toml::to_string(&settings)
            .map_err(|_| invalid())?
            .into_bytes())
    }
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
        b"[hooks.state.other]\ntrusted_hash='kept'\n[features]\nother=true",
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
    for (file, bytes) in &first {
        atomic(file, bytes, existing(file).unwrap().as_deref()).unwrap();
    }
    assert_eq!(hooks.metadata().unwrap().mode() & 0o777, 0o644);
    assert_eq!(plan(&home, &source).unwrap(), first);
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
fn reset_preserves_owner_settings_and_does_not_register_hooks() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let dist = home.join("dist");
    let source = dist.join("codex/config.toml");
    atomic(&source, b"[features]\nmemories=false", None).unwrap();
    let name = ".codex/config.toml";
    let config = home.join(name);
    let initial = b"model='custom'\n[features]\nother=true";
    atomic(&config, initial, None).unwrap();
    install(&home, &dist, false, Some(name), None).unwrap();
    let after = crate::render::table(&config).unwrap();
    assert_eq!(after["model"].as_str(), Some("custom"));
    assert_eq!(after["features"]["other"].as_bool(), Some(true));
    assert_eq!(after["features"]["memories"].as_bool(), Some(false));
    assert!(!home.join(".codex/hooks.json").exists());
    install(&home, &dist, false, None, Some(name)).unwrap();
    assert_eq!(fs::read(&config).unwrap(), initial);
}

#[test]
fn notice_budget_changes_only_on_install() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist");
    let source = root.join("claude/settings.json");
    let original = read(&source, false).unwrap();
    let raw: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(
        raw["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"],
        10
    );
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let codex = home.join(".codex/hooks.json");
    let previous = json!({"hooks":[{"type":"command","command":OLD_NOTICE,"timeout":10}]});
    let keep = json!({"hooks":[{"type":"command","command":"other"}]});
    let start = json!({"hooks":{"PermissionRequest":[previous,keep,previous]}});
    atomic(&codex, &serde_json::to_vec(&start).unwrap(), None).unwrap();
    install(&home, &root.canonicalize().unwrap(), false, None, None).unwrap();
    let claude = load(&home.join(".claude/settings.json")).unwrap();
    let installed = load(&codex).unwrap();
    for client in [&claude, &installed] {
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
