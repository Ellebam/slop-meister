use super::*;

#[test]
fn codex_requires_the_delivered_server_and_rejects_policy_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path();
    let root = ws.join(".codex");
    fs::create_dir(&root).unwrap();
    let exe = env::current_exe().unwrap();
    let server = format!(
        r#"{{ command = {:?}, args = ["action", "jira-write", "--native"], env_vars = ["SLOPMEISTER_SESSION_WORKSPACE", "CODEX_THREAD_ID"] }}"#,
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
        "-cmcp_servers.jira_write.env_vars=[\"HOME\"]",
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

#[test]
fn supervisor_action_accepts_optional_leading_json_flag() {
    let ok = |a: &[&str]| supervisor_action(&a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
    assert_eq!(
        ok(&["slop", "action", "jira-read", "--backlog"]),
        Ok("jira-read".into())
    );
    assert_eq!(
        ok(&["slop", "--json", "action", "jira-read", "--backlog"]),
        Ok("jira-read".into())
    );
    assert_eq!(ok(&["slop", "action", "op"]), Err(DENIED));
    assert_eq!(ok(&["slop", "action", "--json", "jira-read"]), Err(DENIED));
    assert_eq!(ok(&["slop", "--json", "jira-read"]), Err(DENIED));
    assert_eq!(ok(&["slop", "action"]), Err(DENIED));
}

#[test]
fn server_discover_returns_jsonrpc_method_not_found() {
    let id = json!("server-discover-probe-1");
    let reply = discover_error(&id);
    assert_eq!(reply["jsonrpc"], "2.0");
    assert_eq!(reply["id"], id);
    assert!(reply.get("result").is_none());
    assert_eq!(reply["error"]["code"], -32601);
    assert_eq!(reply["error"]["message"], "Method not found");
}

#[test]
fn cross_tool_arguments_are_refused_by_pinning() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path();
    let exe = env::current_exe().unwrap();
    // Claude config with Codex argv must refuse.
    let cfile = ws.join(".claude/service-actions/mcp.json");
    fs::create_dir_all(cfile.parent().unwrap()).unwrap();
    let server = json!({"command":exe,"args":["action","jira-write","--native"]});
    fs::write(
        &cfile,
        json!({"mcpServers":{"jira_write":server}}).to_string(),
    )
    .unwrap();
    let pin = format!(
        r#"mcp_servers.jira_write={{ command = {:?}, args = ["action", "jira-write", "--native"] }}"#,
        exe
    );
    fs::create_dir_all(ws.join(".codex")).unwrap();
    fs::write(ws.join(".codex/config.toml"), &pin).unwrap();
    let codex_args = vec!["codex".into(), "-c".into(), pin];
    let claude_args = vec![
        "claude".into(),
        "--settings".into(),
        ws.join(".claude/access-settings.json")
            .display()
            .to_string(),
        "--mcp-config".into(),
        cfile.display().to_string(),
        "--permission-mode=auto".into(),
    ];
    assert_eq!(pinned(&codex_args, ws, "jira-write", "claude"), Err(DENIED));
    assert_eq!(pinned(&claude_args, ws, "jira-write", "codex"), Err(DENIED));
}

#[test]
fn process_lookup_handles_large_environment_beyond_64kib() {
    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let mut cmd = std::process::Command::new("/bin/cat");
    cmd.arg("-u")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    let pad = "x".repeat(4096);
    for i in 0..24 {
        cmd.env(format!("SLOP_LARGE_ENV_{i}"), &pad);
    }
    let mut child = KillOnDrop(cmd.spawn().unwrap());
    child.0.stdin.as_mut().unwrap().write_all(b"ok").unwrap();
    let mut ready = [0u8; 2];
    child
        .0
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut ready)
        .unwrap();
    assert_eq!(&ready, b"ok");
    let (bin, argv) = os::process(child.0.id() as i32).unwrap();
    assert_eq!(
        bin.canonicalize().unwrap(),
        Path::new("/bin/cat").canonicalize().unwrap()
    );
    assert_eq!(argv, vec!["/bin/cat", "-u"]);
}
