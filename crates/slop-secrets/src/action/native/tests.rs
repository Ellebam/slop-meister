use super::*;

#[test]
fn codex_requires_the_delivered_server_and_rejects_policy_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path();
    let root = ws.join(".codex");
    fs::create_dir(&root).unwrap();
    let exe = env::current_exe().unwrap();
    let server = format!(
        r#"{{ command = {:?}, args = ["action", "jira-write", "--native"] }}"#,
        exe
    );
    let pin = format!("mcp_servers.jira_write={server}");
    let file = root.join("config.toml");
    fs::write(&file, &pin).unwrap();
    let mut args = vec!["codex".into(), "-c".into(), pin];
    let check = |args: &[String]| pinned(args, ws, "jira-write", "codex");
    assert_eq!(check(&args), Ok(()));
    assert_eq!(check(&args[..1]), Err(DENIED));
    for opt in [
        "--profile=x",
        "-a=never",
        "--worktree",
        "-capproval_policy=never",
        "-cprojects .a=1",
        "-cmcp_servers.jira_write.command=1",
    ] {
        args.push(opt.into());
        assert_eq!(check(&args), Err(DENIED));
        args.pop();
    }
    fs::write(file, "mcp_servers.jira_write = {}").unwrap();
    assert_eq!(check(&args), Err(DENIED));
}

#[test]
fn claude_requires_the_settings_and_one_permission_mode() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path();
    let root = ws.join(".claude");
    let file = root.join("service-actions/mcp.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let server =
        json!({"command":env::current_exe().unwrap(),"args":["action","jira-write","--native"]});
    fs::write(
        &file,
        json!({"mcpServers":{"jira_write":server}}).to_string(),
    )
    .unwrap();
    let mut args = vec![
        "claude".into(),
        "--settings".into(),
        root.join("access-settings.json").display().to_string(),
        "--mcp-config".into(),
        file.display().to_string(),
        "--permission-mode=auto".into(),
    ];
    assert_eq!(pinned(&args, ws, "jira-write", "claude"), Ok(()));
    args.push("--dangerously-skip-permissions".into());
    assert_eq!(pinned(&args, ws, "jira-write", "claude"), Err(DENIED));
}

#[test]
fn cancellation_stops_before_provider_access() {
    let args = ["--update-page", "1", "--body", "demo", "--if-version", "2"].map(String::from);
    let data = json!({"action":"confluence-write"});
    assert_eq!(profile::execute(&data, &args, &|| true), Err("CANCELLED"));
}
