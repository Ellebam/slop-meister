use super::payload::Files;
use serde_json::{Value, json};
#[cfg(test)]
use slop_core::api::state;
use std::path::Path;

#[test]
fn action_config_binds_each_client_and_readonly_mode() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let dir = home.join(".config/slopmeister/access/sample");
    fs::create_dir_all(&dir).unwrap();
    let profile = json!({"plot":"sample","action":"jira-read","vault_id":"a".repeat(26),"vault_name":"sample","account_id":"b".repeat(26),"token_file":"/unused","origin":"https://example.invalid","expected_user":"sample","pat_ref":"op://sample/item/field"});
    state::save(&dir.join("jira-read.json"), &profile).unwrap();
    let ws = home.join("worker");
    let session =
        json!({"plot":"sample","service_actions":["jira-read","jira-write"],"worktree":ws});
    let mut files = Files::new();
    let mut config = String::new();
    apply(
        &mut files,
        &mut config,
        &session,
        Path::new("/pinned/slop"),
        &home,
        slop_policy::rules::SOURCE,
    )
    .unwrap();
    for path in files.keys() {
        let root = path.split('/').next().unwrap();
        assert!(
            super::check::ROOTS.contains(&root),
            "unmanaged worker file {path}"
        );
    }
    for tool in ["codex", "claude"] {
        let (bytes, mode) = &files[&format!(".{tool}/service-actions/jira-read/config.json")];
        assert_eq!(*mode, 0o400);
        assert_eq!(serde_json::from_slice::<Value>(bytes).unwrap(), profile);
        let (bytes, mode) = &files[&format!(".{tool}/service-actions/jira-write/config.json")];
        assert_eq!(*mode, 0o400);
        let value: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(value["native"]["workspace"], json!(ws));
        assert_eq!(value["native"]["tool"], tool);
        assert_eq!(value["action"], "jira-write");
    }
    let parsed: toml::Table = config.parse().unwrap();
    let codex_server = parsed["mcp_servers"]["jira_write"].as_table().unwrap();
    assert_eq!(
        codex_server["env_vars"],
        toml::Value::Array(vec![
            toml::Value::String("SLOPMEISTER_SESSION_WORKSPACE".into()),
            toml::Value::String("CODEX_THREAD_ID".into()),
        ])
    );
    assert!(codex_server.get("env").is_none());
    assert_eq!(codex_server["tool_timeout_sec"].as_integer(), Some(2160));
    let (claude_mcp, mode) = &files[".claude/service-actions/mcp.json"];
    assert_eq!(*mode, 0o444);
    assert_eq!(
        serde_json::from_slice::<Value>(claude_mcp).unwrap(),
        json!({
            "mcpServers": {
                "jira_write": {
                    "command": "/pinned/slop",
                    "args": ["action", "jira-write", "--native"],
                    "timeout": 2_160_000
                }
            }
        })
    );
    assert!(config.contains("/pinned/slop"));
    assert!(
        !files
            .keys()
            .any(|k| k.starts_with(".agents/service-actions/") || k.starts_with(".agents/plugins/")),
        "claude/codex workspaces must not receive agy action files"
    );
}

#[test]
fn an_earlier_release_gets_the_present_limits_once() {
    let old = r#"{"mcpServers":{"jira_write":{"args":["action"],"command":"/slop"}}}"#;
    let codex = "[mcp_servers.jira_write]\nrequired=true\ntool_timeout_sec=960\n";
    for (key, text, wanted) in [
        (CLAUDE_SERVERS, old, "\"timeout\":2160000"),
        (AGY_SERVERS, old, "\"timeoutSeconds\":2160"),
        (".codex/config.toml", codex, "\ntool_timeout_sec=2160\n"),
    ] {
        let new = limits(key, text.into()).unwrap();
        assert!(new.contains(wanted), "{new}");
        assert_eq!(limits(key, new.clone()).unwrap(), new);
    }
    let other = limits(".codex/hooks.json", old.into()).unwrap();
    assert_eq!(other, old);
}

#[test]
fn agy_action_config_emits_readonly_profiles_and_plugin() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let dir = home.join(".config/slopmeister/access/sample");
    fs::create_dir_all(&dir).unwrap();
    let profile = json!({"plot":"sample","action":"jira-read","vault_id":"a".repeat(26),"vault_name":"sample","account_id":"b".repeat(26),"token_file":"/unused","origin":"https://example.invalid","expected_user":"sample","pat_ref":"op://sample/item/field"});
    state::save(&dir.join("jira-read.json"), &profile).unwrap();
    let ws = home.join("worker");
    let session = json!({"plot":"sample","tool":"agy","service_actions":["jira-read","jira-write"],"worktree":ws});
    let mut files = Files::new();
    let mut config = String::new();
    apply(
        &mut files,
        &mut config,
        &session,
        Path::new("/pinned/slop"),
        &home,
        slop_policy::rules::SOURCE,
    )
    .unwrap();
    for path in files.keys() {
        let root = path.split('/').next().unwrap();
        assert!(
            super::check::ROOTS.contains(&root),
            "unmanaged worker file {path}"
        );
    }
    let (read_bytes, read_mode) = &files[".agents/service-actions/agy/jira-read/config.json"];
    assert_eq!(*read_mode, 0o400);
    assert_eq!(
        serde_json::from_slice::<Value>(read_bytes).unwrap(),
        profile
    );
    let (write_bytes, write_mode) = &files[".agents/service-actions/agy/jira-write/config.json"];
    assert_eq!(*write_mode, 0o400);
    let value: Value = serde_json::from_slice(write_bytes).unwrap();
    assert_eq!(value["native"]["workspace"], json!(ws));
    assert_eq!(value["native"]["tool"], "agy");
    assert_eq!(value["action"], "jira-write");
    let (plugin_bytes, plugin_mode) = &files[".agents/plugins/slop-service-actions/plugin.json"];
    assert_eq!(*plugin_mode, 0o400);
    assert_eq!(
        serde_json::from_slice::<Value>(plugin_bytes).unwrap(),
        json!({"name": "slop-service-actions"})
    );
    let (mcp_bytes, mcp_mode) = &files[".agents/plugins/slop-service-actions/mcp_config.json"];
    assert_eq!(*mcp_mode, 0o400);
    assert_eq!(
        serde_json::from_slice::<Value>(mcp_bytes).unwrap(),
        json!({"mcpServers": {"jira_write": {"command": "/pinned/slop", "args": ["action", "jira-write", "--native"], "timeoutSeconds": 2160}}})
    );
}

// A write waits up to 1810 seconds for the approval and then runs for up to 300. Without a
// limit of our own agy ends the call after three minutes and Claude after 30.
const TOOL_SECONDS: u32 = 2160;
const CLAUDE_SERVERS: &str = ".claude/service-actions/mcp.json";
const AGY_SERVERS: &str = ".agents/plugins/slop-service-actions/mcp_config.json";

/// Gives the write tools of a session from an earlier release the present limit.
pub(super) fn limits(key: &str, text: String) -> Result<String, String> {
    let (field, limit) = match key {
        ".codex/config.toml" => {
            let limit = format!("\ntool_timeout_sec={TOOL_SECONDS}\n");
            return Ok(text.replace("\ntool_timeout_sec=960\n", &limit));
        }
        CLAUDE_SERVERS => ("timeout", TOOL_SECONDS * 1000),
        AGY_SERVERS => ("timeoutSeconds", TOOL_SECONDS),
        _ => return Ok(text),
    };
    let mut config: Value =
        serde_json::from_str(&text).map_err(|_| "invalid service configuration")?;
    let servers = config["mcpServers"].as_object_mut();
    for server in servers.ok_or("invalid service configuration")?.values_mut() {
        server[field] = json!(limit);
    }
    Ok(format!("{config}\n"))
}

pub(super) fn apply(
    files: &mut Files,
    codex: &mut String,
    s: &Value,
    binary: &Path,
    home: &Path,
    source_rules: &str,
) -> Result<(), String> {
    let plot = s["plot"]
        .as_str()
        .filter(|v| crate::plots::name(v))
        .ok_or("missing planet")?;
    let mut servers = json!({});
    let mut agy_servers = json!({});
    let agy = s["tool"] == "agy";
    for value in s["service_actions"].as_array().ok_or("missing actions")? {
        let action = value
            .as_str()
            .filter(|a| {
                matches!(
                    *a,
                    "jira-read"
                        | "jira-write"
                        | "confluence-read"
                        | "confluence-write"
                        | "asc-read"
                )
            })
            .ok_or("unsupported service action")?;
        let source = action.replace("-write", "-read");
        let mut profile = slop_core::api::validate::service_profile(home, plot, &source)?
            .ok_or("missing or unsafe service profile")?;
        let write = action.ends_with("-write");
        let mut why = None;
        if write {
            profile["action"] = value.clone();
            profile.as_object_mut().unwrap().remove("backlog_jql");
            let name = action.replace('-', "_");
            let args = json!(["action", action, "--native"]);
            servers[&name] = json!({"command":binary,"args":args,"timeout":TOOL_SECONDS * 1000});
            if agy {
                agy_servers[&name] =
                    json!({"command":binary,"args":args,"timeoutSeconds":TOOL_SECONDS});
            }
            codex.push_str(&format!(
                "\n[mcp_servers.{name}]\ncommand={}\nargs={args}\nenv_vars=[\"SLOPMEISTER_SESSION_WORKSPACE\",\"CODEX_THREAD_ID\"]\nrequired=true\ntool_timeout_sec={TOOL_SECONDS}\n",
                json!(binary)
            ));
            let policy: toml::Table = source_rules.parse().map_err(|_| "invalid service policy")?;
            why = Some(
                policy
                    .get("service_action")
                    .and_then(|v| v.as_array())
                    .and_then(|a| {
                        a.iter()
                            .find(|r| r.get("action").and_then(|v| v.as_str()) == Some(action))
                    })
                    .and_then(|r| r.get("why").and_then(|v| v.as_str()))
                    .ok_or("no intent policy")?
                    .to_owned(),
            );
        }
        for tool in ["claude", "codex"] {
            if let Some(reason) = &why {
                let cli = crate::clients::binary(tool, home).unwrap_or_default();
                profile["native"] =
                    json!({"tool":tool,"workspace":s["worktree"],"why":reason,"cli":cli});
            }
            files.insert(
                format!(".{tool}/service-actions/{action}/config.json"),
                (format!("{profile:#}\n").into_bytes(), 0o400),
            );
        }
        if agy {
            if let Some(reason) = &why {
                let cli = crate::clients::binary("agy", home).unwrap_or_default();
                profile["native"] =
                    json!({"tool":"agy","workspace":s["worktree"],"why":reason,"cli":cli});
            }
            files.insert(
                format!(".agents/service-actions/agy/{action}/config.json"),
                (format!("{profile:#}\n").into_bytes(), 0o400),
            );
        }
    }
    if servers != json!({}) {
        files.insert(
            CLAUDE_SERVERS.into(),
            (
                format!("{}\n", json!({"mcpServers":servers})).into_bytes(),
                0o444,
            ),
        );
    }
    if agy && agy_servers != json!({}) {
        files.insert(
            ".agents/plugins/slop-service-actions/plugin.json".into(),
            (
                format!("{}\n", json!({"name":"slop-service-actions"})).into_bytes(),
                0o400,
            ),
        );
        files.insert(
            AGY_SERVERS.into(),
            (
                format!("{}\n", json!({"mcpServers":agy_servers})).into_bytes(),
                0o400,
            ),
        );
    }
    Ok(())
}

pub(super) fn apply_agy(
    files: &mut Files,
    s: &Value,
    binary: &Path,
    home: &Path,
    source_rules: &str,
) -> Result<(), String> {
    let mut all = Files::new();
    let mut codex = String::new();
    apply(&mut all, &mut codex, s, binary, home, source_rules)?;
    for (name, entry) in all {
        if name.starts_with(".agents/") {
            files.insert(name, entry);
        }
    }
    Ok(())
}
