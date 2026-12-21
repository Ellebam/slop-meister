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
    let (claude_mcp, mode) = &files[".claude/service-actions/mcp.json"];
    assert_eq!(*mode, 0o444);
    assert_eq!(
        serde_json::from_slice::<Value>(claude_mcp).unwrap(),
        json!({
            "mcpServers": {
                "jira_write": {
                    "command": "/pinned/slop",
                    "args": ["action", "jira-write", "--native"]
                }
            }
        })
    );
    assert!(config.contains("/pinned/slop"));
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
        .ok_or("missing plot")?;
    let mut servers = json!({});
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
        if write {
            profile["action"] = value.clone();
            profile.as_object_mut().unwrap().remove("backlog_jql");
            let name = action.replace('-', "_");
            let args = json!(["action", action, "--native"]);
            servers[&name] = json!({"command":binary,"args":args});
            codex.push_str(&format!(
                "\n[mcp_servers.{name}]\ncommand={}\nargs={args}\nenv_vars=[\"SLOPMEISTER_SESSION_WORKSPACE\",\"CODEX_THREAD_ID\"]\nrequired=true\ntool_timeout_sec=960\n",
                json!(binary)
            ));
        }
        for tool in ["claude", "codex"] {
            if write {
                let policy: toml::Table =
                    source_rules.parse().map_err(|_| "invalid service policy")?;
                let why = policy
                    .get("service_action")
                    .and_then(|v| v.as_array())
                    .and_then(|a| {
                        a.iter()
                            .find(|r| r.get("action").and_then(|v| v.as_str()) == Some(action))
                    })
                    .and_then(|r| r.get("why").and_then(|v| v.as_str()))
                    .ok_or("no intent policy")?;
                let cli = crate::clients::binary(tool, home).unwrap_or_default();
                profile["native"] =
                    json!({"tool":tool,"workspace":s["worktree"],"why":why,"cli":cli});
            }
            files.insert(
                format!(".{tool}/service-actions/{action}/config.json"),
                (format!("{profile:#}\n").into_bytes(), 0o400),
            );
        }
    }
    if servers != json!({}) {
        files.insert(
            ".claude/service-actions/mcp.json".into(),
            (
                format!("{}\n", json!({"mcpServers":servers})).into_bytes(),
                0o444,
            ),
        );
    }
    Ok(())
}
