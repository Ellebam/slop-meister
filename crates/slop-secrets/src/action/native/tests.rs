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
    assert_eq!(
        profile::execute(&data, &args, None, &|| true),
        Err("CANCELLED")
    );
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
    assert_eq!(pinned(&codex_args, ws, "jira-write", "agy"), Err(DENIED));
    assert_eq!(pinned(&claude_args, ws, "jira-write", "agy"), Err(DENIED));
}

#[test]
fn agy_requires_no_server_pinned_settings_plugin_and_strict_flags() {
    use slop_core::api::hex;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().canonicalize().unwrap();
    let cfg_dir = ws.join(".slopmeister-config");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o700)).unwrap();

    let exe = env::current_exe().unwrap().canonicalize().unwrap();
    let settings_rel = ".agents/agy-settings.json";
    let plugin_rel = ".agents/plugins/slop-service-actions/plugin.json";
    let mcp_rel = ".agents/plugins/slop-service-actions/mcp_config.json";
    let settings_bytes = json!({
        "useG1Credits": false,
        "toolPermission": "always-proceed",
        "enableTerminalSandbox": false,
        "trustedWorkspaces": [ws],
    })
    .to_string()
    .into_bytes();
    let plugin_bytes = json!({"name": "slop-service-actions"})
        .to_string()
        .into_bytes();
    let mcp_bytes = json!({
        "mcpServers": {
            "jira_write": {
                "command": exe,
                "args": ["action", "jira-write", "--native"],
            }
        }
    })
    .to_string()
    .into_bytes();
    for (rel, bytes) in [
        (settings_rel, &settings_bytes),
        (plugin_rel, &plugin_bytes),
        (mcp_rel, &mcp_bytes),
    ] {
        let path = ws.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    }
    let state = json!({
        "files": {
            settings_rel: [hex::sha256(&settings_bytes), 0o400],
            plugin_rel: [hex::sha256(&plugin_bytes), 0o400],
            mcp_rel: [hex::sha256(&mcp_bytes), 0o400],
        }
    });
    slop_core::api::state::save(&cfg_dir.join("state.json"), &state).unwrap();

    let settings_path = ws.join(settings_rel).display().to_string();
    let base = vec![
        "agy".into(),
        "--no-server".into(),
        "--settings".into(),
        settings_path.clone(),
        "--model".into(),
        "gemini-4-neon-high".into(),
        "-i".into(),
        "Mode: spine".into(),
    ];
    assert_eq!(pinned(&base, &ws, "jira-write", "agy"), Ok(()));
    // = form is also accepted.
    let eq_args = vec![
        "agy".into(),
        "--no-server".into(),
        format!("--settings={settings_path}"),
        "--model=gemini-4-neon-high".into(),
        "--prompt-interactive=hello".into(),
    ];
    assert_eq!(pinned(&eq_args, &ws, "jira-write", "agy"), Ok(()));

    // Missing --no-server or missing/wrong --settings refuses.
    let missing_no_server = vec![
        "agy".into(),
        "--settings".into(),
        settings_path.clone(),
        "--model".into(),
        "gemini-4-neon-high".into(),
    ];
    assert_eq!(
        pinned(&missing_no_server, &ws, "jira-write", "agy"),
        Err(DENIED)
    );
    let missing_settings = vec!["agy".into(), "--no-server".into()];
    assert_eq!(
        pinned(&missing_settings, &ws, "jira-write", "agy"),
        Err(DENIED)
    );
    let wrong_settings = vec![
        "agy".into(),
        "--no-server".into(),
        "--settings".into(),
        r#"{"useG1Credits":false}"#.into(),
    ];
    assert_eq!(
        pinned(&wrong_settings, &ws, "jira-write", "agy"),
        Err(DENIED)
    );

    // Duplicate allowed flags and every extra/dangerous agy flag refuse.
    for extra in [
        vec!["--no-server"],
        vec!["--settings", &settings_path],
        vec!["--model", "other"],
        vec!["-i", "second"],
        vec!["--server"],
        vec!["--remote-agent"],
        vec!["--remote-control"],
        vec!["--hub"],
        vec!["--hub-port", "4400"],
        vec!["--add-dir", "/tmp"],
        vec!["--agent", "other"],
        vec!["--project", "p"],
        vec!["--new-project"],
        vec!["--conversation", "abc"],
        vec!["-r", "abc"],
        vec!["--resume", "abc"],
        vec!["-c"],
        vec!["--continue"],
        vec!["--dangerously-skip-permissions"],
        vec!["--sandbox"],
        vec!["--mode", "plan"],
        vec!["-p", "hi"],
        vec!["--print", "hi"],
        vec!["--prompt", "hi"],
        vec!["--"],
        vec!["acp"],
    ] {
        let mut bad = base.clone();
        bad.extend(extra.iter().map(|s| (*s).to_owned()));
        assert_eq!(
            pinned(&bad, &ws, "jira-write", "agy"),
            Err(DENIED),
            "expected refusal for {extra:?}"
        );
    }

    // Mode change or tampered plugin/settings content refuses.
    let mcp_path = ws.join(mcp_rel);
    fs::set_permissions(&mcp_path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(pinned(&base, &ws, "jira-write", "agy"), Err(DENIED));
    let mut tampered = mcp_bytes.clone();
    tampered.push(b' ');
    fs::write(&mcp_path, &tampered).unwrap();
    fs::set_permissions(&mcp_path, fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(pinned(&base, &ws, "jira-write", "agy"), Err(DENIED));
    fs::set_permissions(&mcp_path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&mcp_path, &mcp_bytes).unwrap();
    fs::set_permissions(&mcp_path, fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(pinned(&base, &ws, "jira-write", "agy"), Ok(()));

    // Cross-tool check: agy args refused for claude and codex.
    assert_eq!(pinned(&base, &ws, "jira-write", "claude"), Err(DENIED));
    assert_eq!(pinned(&base, &ws, "jira-write", "codex"), Err(DENIED));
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
