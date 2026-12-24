use super::guard;
use serde_json::json;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};

#[test]
fn patch_target_and_link_are_checked_before_writing() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let private = home.join(".codex/memories");
    fs::create_dir_all(&private).unwrap();
    symlink(&private, home.join("linked")).unwrap();
    for (target, deny) in [
        ("notes.md", false),
        ("linked/new", true),
        (".codex/Memories/a", true),
        (".codex/memories_old/notes", false),
        (".claude/projects/demo/memory/a", true),
    ] {
        let event = json!({"tool_name":"apply_patch","cwd":home,"tool_input":{"command":format!("*** Move to: {target}")}});
        let (status, reply) = guard(false, &event, home, None, &[]);
        assert_eq!(status, 0);
        if deny {
            assert_eq!(
                reply.unwrap()["hookSpecificOutput"]["permissionDecision"],
                "deny",
                "{target}"
            );
        } else {
            assert!(reply.is_none(), "{target}");
        }
    }
    assert_eq!(
        guard(
            false,
            &json!({}),
            std::path::Path::new("relative"),
            None,
            &[]
        ),
        (2, None)
    );
}

#[test]
fn home_and_session_are_both_enforced() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let file = home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let decide = |line: &str, session: Option<&str>, cwd: &std::path::Path| {
        let event = json!({"toolCall":{"args":{"CommandLine":line}},"cwd":cwd});
        let (status, result) = guard(true, &event, home, session, &[]);
        assert_eq!(status, 0);
        result.unwrap()["decision"].as_str().unwrap().to_owned()
    };
    assert_eq!(decide("echo ok", None, home), "deny");
    fs::write(
        &file,
        crate::api::render(crate::api::Client::Agy, crate::rules::SOURCE).unwrap(),
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let session = Some(r#"["command(example write)"]"#);
    for (line, result) in [
        ("echo ok", "allow"),
        ("gh api --method GET repos/demo", "allow"),
        ("gh api --method POST repos/demo", "deny"),
        ("echo ok | sh -lc 'example write file'", "deny"),
        ("echo $(example write)", "deny"),
        ("A='one two' example 2>/dev/null write", "deny"),
        ("example read", "allow"),
    ] {
        assert_eq!(decide(line, session, home), result, "{line}");
    }
    assert_eq!(decide("echo ok", Some("invalid"), home), "deny");
    let bot = home.join(".orca/bots/agent");
    fs::create_dir_all(&bot).unwrap();
    let terminal = "/usr/bin/orca-ide terminal close";
    assert_eq!(decide(terminal, None, home), "deny");
    assert_eq!(decide(terminal, None, &bot), "allow");
    assert_eq!(
        decide(
            terminal,
            Some(r#"["command(/usr/bin/orca-ide terminal close)"]"#),
            &bot
        ),
        "deny"
    );
    let source = format!(
        r#"{}
[[command]]
prefixes = ["* bot item set --ask*", "* bot item set * --ask*"]
decision = "deny"
why = "Keep approval requests on the board."
"#,
        crate::rules::SOURCE
    );
    let settings = crate::api::render(crate::api::Client::Agy, &source).unwrap();
    fs::write(&file, settings).unwrap();
    for (line, result) in [
        ("orca bot item set --ask question", "deny"),
        (
            "/usr/bin/orca-ide bot item set --id demo --ask-file file",
            "deny",
        ),
        ("orca bot item set --comment text", "allow"),
        (
            "/usr/bin/orca-ide bot item set --id demo --comment-file file",
            "allow",
        ),
    ] {
        assert_eq!(decide(line, None, &bot), result, "{line}");
    }
}

#[test]
fn recorded_events_enforce_private_memory_and_command_rules() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        &file,
        crate::api::render(crate::api::Client::Agy, crate::rules::SOURCE).unwrap(),
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let cases = [
        (
            false,
            json!({"tool_name":"Bash","tool_input":{"command":"echo hello"}}),
            None,
        ),
        (
            false,
            json!({"tool_name":"apply_patch","cwd":home.path(),"tool_input":{"command":"*** Update File: .codex/memories/notes.md"}}),
            Some(super::MEMORY),
        ),
        (
            false,
            json!({"tool_name":"apply_patch","cwd":home.path(),"tool_input":{"command":"*** Add File: notes.md"}}),
            None,
        ),
        (
            false,
            json!({"tool_name":"Bash","tool_input":null}),
            Some(super::MEMORY),
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"gh api -X GET repos/demo"}}}),
            None,
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"gh api -X POST repos/demo"}}}),
            Some("command(regex:"),
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"echo ok | sh -c 'example write file'"}}}),
            Some("command(example write)"),
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"echo $(case x in item) example write ;; esac)"}}}),
            Some("command(example write)"),
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"echo 'first\nexample write file\nlast'"}}}),
            Some("command(example write)"),
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"example write; example delete"}}}),
            Some("command(example write)"),
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"echo hello"}}}),
            None,
        ),
        (
            false,
            json!({"tool_name":"Bash","tool_input":{"command":"defaults write -g AppleLanguages -array de"}}),
            Some(super::DEFAULTS_GLOBAL),
        ),
        (
            false,
            json!({"tool_name":"Bash","tool_input":{"command":"defaults write /sim/.GlobalPreferences AppleLanguages -array de"}}),
            Some(super::DEFAULTS_GLOBAL),
        ),
        (
            false,
            json!({"tool_name":"Bash","tool_input":{"command":"defaults delete /sim/.GlobalPreferences.plist AppleLanguages"}}),
            Some(super::DEFAULTS_GLOBAL),
        ),
        (
            false,
            json!({"tool_name":"Bash","tool_input":{"command":"xcrun simctl spawn 1234 defaults write -g AppleLanguages -array de"}}),
            None,
        ),
        (
            false,
            json!({"tool_name":"Bash","tool_input":{"command":"defaults read -g AppleLanguages"}}),
            None,
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"defaults write /sim/.GlobalPreferences AppleLanguages -array de"}}}),
            Some(super::DEFAULTS_GLOBAL),
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"/usr/bin/defaults -currentHost delete NSGlobalDomain AppleLanguages"}}}),
            Some(super::DEFAULTS_GLOBAL),
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"xcrun simctl spawn 1234 defaults write -g AppleLanguages -array de"}}}),
            None,
        ),
        (
            true,
            json!({"toolCall":{"args":{"CommandLine":"defaults read -g AppleLanguages"}}}),
            None,
        ),
    ];
    let session = r#"["command(example delete)", "command(example write)"]"#;
    for (agy, event, reason) in cases {
        let (status, reply) = guard(agy, &event, home.path(), Some(session), &[]);
        assert_eq!(status, 0);
        if agy {
            let value = reply.unwrap();
            if let Some(reason) = reason {
                assert_eq!(value["decision"], "deny", "{event}");
                assert!(
                    value["reason"].as_str().unwrap().contains(reason),
                    "{value}"
                );
            } else {
                assert_eq!(value, json!({"decision":"allow"}), "{event}");
            }
        } else {
            assert_eq!(reply, reason.map(|r| json!({"hookSpecificOutput":{
                "hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":r
            }})), "{event}");
        }
    }
}

#[test]
fn registrations_block_when_the_guard_cannot_run() {
    use super::{AGY_GUARD, CODEX_GUARD};
    use std::process::Command;

    let home = tempfile::tempdir().unwrap();
    let run = |hook: &str| {
        Command::new("/bin/sh")
            .args(["-c", hook])
            .env_clear()
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    let failed = || {
        let codex = run(CODEX_GUARD);
        assert_eq!(codex.status.code(), Some(2));
        assert!(codex.stdout.is_empty());
        let agy = run(AGY_GUARD);
        assert!(agy.status.success());
        let reply: serde_json::Value = serde_json::from_slice(&agy.stdout).unwrap();
        assert_eq!(reply["decision"], "deny");
    };
    failed();
    let binary = home.path().join(".local/bin/slop");
    fs::create_dir_all(binary.parent().unwrap()).unwrap();
    slop_testkit::api::write_program(&binary, "#!/bin/sh\nprintf partial\nexit 1\n", 0o700);
    failed();
    slop_testkit::api::write_program(
        &binary,
        r#"#!/bin/sh
case "$*" in
    "hook guard") exit 0 ;;
    "hook agy-guard") echo '{"decision":"allow"}' ;;
    *) exit 1 ;;
esac
"#,
        0o700,
    );
    let codex = run(CODEX_GUARD);
    assert!(codex.status.success());
    assert!(codex.stdout.is_empty());
    let agy = run(AGY_GUARD);
    assert!(agy.status.success());
    assert_eq!(agy.stdout, b"{\"decision\":\"allow\"}\n");
}

#[test]
fn a_turn_end_line_reports_a_missing_program_once() {
    use slop_testkit::api::write_program;
    use std::{io::Write, process};

    let home = tempfile::tempdir().unwrap();
    let program = home.path().join("slop");
    let run = |agy, event: &str, workspace: Option<&str>| {
        let mut child = process::Command::new("/bin/sh")
            .args(["-c", &super::turn_end(program.to_str().unwrap(), agy)])
            .env_remove("SLOPMEISTER_SESSION_WORKSPACE")
            .envs(workspace.map(|ws| ("SLOPMEISTER_SESSION_WORKSPACE", ws)))
            .stdin(process::Stdio::piped())
            .stdout(process::Stdio::piped())
            .stderr(process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(event.as_bytes()).unwrap();
        drop(input);
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let failed = || {
        for (agy, second, decision, quiet) in [
            (false, "stop_hook_active", "block", ""),
            (
                true,
                "continuationActive",
                "continue",
                "{\"decision\":\"\"}\n",
            ),
        ] {
            let event = json!({second: false, "text": "it's \"quoted\" $HOME"}).to_string();
            let reply: serde_json::Value =
                serde_json::from_str(&run(agy, &event, Some("/work"))).unwrap();
            assert_eq!(reply["decision"], decision);
            let reason = reply["reason"].as_str().unwrap();
            assert!(reason.contains("the slop program is missing or failed"));
            assert_eq!(run(agy, &event, None), quiet);
            for again in [
                json!({second: true}).to_string(),
                format!("{{\"{second}\": true}}"),
            ] {
                assert_eq!(run(agy, &again, Some("/work")), quiet);
            }
        }
    };
    failed();
    write_program(&program, "#!/bin/sh\nprintf partial\nexit 1\n", 0o700);
    failed();
    write_program(
        &program,
        "#!/bin/sh\n[ \"$*\" = 'hook turn-end' ] && cat\n",
        0o700,
    );
    for text in ["", "it's \"quoted\" $HOME \\n"] {
        let shown = run(false, text, Some("/work"));
        assert_eq!(shown.trim_end_matches('\n'), text);
    }
}

#[test]
fn signal_transitions_respect_the_directory_lock() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let id = "39d64f99-acfb-4174-8ded-638d585c0d19";
    let path = home
        .join(".local/state/slopmeister/prompt-signals")
        .join(format!("claude-{id}.json"));
    let event = |name| json!({"hook_event_name":name, "session_id":id});
    super::state::handle(&home, event("SessionStart"), &[]).unwrap();

    let read = || slop_core::state::load::<serde_json::Value>(&path).unwrap();
    let mut waiting = read();
    assert_eq!(waiting["state"], "clear");
    assert_eq!(waiting["session_id"], id);
    let lock = fs::File::open(path.parent().unwrap()).unwrap();
    lock.lock().unwrap();
    waiting["state"] = "waiting".into();
    slop_core::state::save(&path, &waiting).unwrap();
    assert!(super::state::handle(&home, event("Stop"), &[]).is_none());
    assert_eq!(read(), waiting);
    drop(lock);
    super::state::handle(&home, event("Stop"), &[]).unwrap();
    assert_eq!(read()["state"], "clear");
}

#[test]
fn a_large_request_keeps_the_native_response_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = serde_json::to_vec(&json!({
        "tool_name": "apply_patch", "cwd": dir.path(),
        "tool_input": {"command":"*** Update File: .codex/memories/note", "content":"private example".repeat(65_000)}
    })).unwrap();
    assert!(bytes.len() < 1_048_576);
    bytes.resize(1_048_576, b' ');
    let event = super::read_event(bytes.as_slice());
    assert_eq!(event["tool_name"], "apply_patch");
    let (status, reply) = guard(false, &event, dir.path(), None, &[]);
    assert_eq!(status, 0);
    let response = reply.unwrap();
    assert_eq!(response["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(response.to_string().len() < 512);
    assert!(!response.to_string().contains("private example"));

    // Extra whitespace is valid JSON. The byte limit alone must refuse it.
    bytes.push(b' ');
    assert!(super::read_event(bytes.as_slice()).is_null());
}

#[test]
fn patch_guard_shares_one_link_limit_across_nested_paths() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let mut target = String::from(".");
    for i in 0..10 {
        let name = format!("level{i}");
        symlink(&target, home.join(&name)).unwrap();
        target = name;
    }
    let event = |depth| {
        json!({"cwd":home, "tool_name":"apply_patch",
        "tool_input":{"command":format!("*** Add File: {}file", "level9/".repeat(depth))}})
    };
    assert_eq!(guard(false, &event(4), &home, None, &[]), (0, None));
    assert_eq!(guard(false, &event(5), &home, None, &[]), (2, None));
}

#[test]
fn host_global_defaults_writes_are_refused_while_simctl_and_reads_stay_allowed() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let file = home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        &file,
        crate::api::render(crate::api::Client::Agy, crate::rules::SOURCE).unwrap(),
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();

    for cmd in [
        "defaults write -g AppleLanguages -array de",
        "defaults write -globalDomain AppleLanguages -array de",
        "defaults write NSGlobalDomain AppleLanguages -array de",
        r#"defaults write "/Users/dev/Library/Developer/CoreSimulator/Devices/1234/data/Library/Preferences/.GlobalPreferences" AppleLanguages -array de"#,
        "defaults write /path/to/.GlobalPreferences.plist AppleLanguages -array de",
        r#"defaults write "/Users/My Name/.GlobalPreferences" AppleLanguages -array de"#,
        "defaults delete -g AppleLanguages",
        "defaults delete -globalDomain AppleLanguages",
        "defaults delete NSGlobalDomain AppleLanguages",
        "defaults delete /path/to/.GlobalPreferences AppleLanguages",
        "defaults delete /path/to/.GlobalPreferences.plist AppleLanguages",
        "defaults -currentHost write -g AppleLanguages -array de",
        "defaults -host local write NSGlobalDomain AppleLanguages -array de",
        "/usr/bin/defaults write -g AppleLanguages -array de",
        "sh -c 'defaults write -g AppleLanguages -array de'",
    ] {
        let codex_ev = json!({"tool_name": "Bash", "cwd": home, "tool_input": {"command": cmd}});
        let (status, reply) = guard(false, &codex_ev, home, None, &[]);
        assert_eq!(status, 0, "codex status: {cmd}");
        let output = reply.unwrap_or_else(|| panic!("codex allowed: {cmd}"));
        assert_eq!(
            output["hookSpecificOutput"]["permissionDecision"], "deny",
            "codex decision: {cmd}"
        );
        assert!(
            output["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .contains("xcrun simctl spawn <udid> defaults write -g"),
            "codex reason: {cmd}"
        );

        let agy_ev = json!({"toolCall": {"args": {"CommandLine": cmd}}, "cwd": home});
        let (status, reply) = guard(true, &agy_ev, home, None, &[]);
        assert_eq!(status, 0, "agy status: {cmd}");
        let output = reply.unwrap();
        assert_eq!(output["decision"], "deny", "agy decision: {cmd}");
        assert!(
            output["reason"]
                .as_str()
                .unwrap()
                .contains("xcrun simctl spawn <udid> defaults write -g"),
            "agy reason: {cmd}"
        );
    }

    for cmd in [
        "xcrun simctl spawn 1234-ABCD defaults write -g AppleLanguages -array de",
        "xcrun simctl spawn booted defaults delete -g AppleLanguages",
        "defaults read -g AppleLanguages",
        "defaults read /path/to/.GlobalPreferences AppleLanguages",
        "defaults write com.example.app Locale de",
        "defaults write com.example.app Flag -g",
    ] {
        let codex_ev = json!({"tool_name": "Bash", "cwd": home, "tool_input": {"command": cmd}});
        assert_eq!(
            guard(false, &codex_ev, home, None, &[]),
            (0, None),
            "codex: {cmd}"
        );
        let agy_ev = json!({"toolCall": {"args": {"CommandLine": cmd}}, "cwd": home});
        let (status, reply) = guard(true, &agy_ev, home, None, &[]);
        assert_eq!(status, 0, "agy status: {cmd}");
        assert_eq!(reply.unwrap()["decision"], "allow", "agy: {cmd}");
    }
}

#[test]
fn agy_guard_names_settings_it_cannot_use() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let file = home.join(super::AGY_SETTINGS);
    let reason = || {
        let event = json!({"toolCall":{"args":{"CommandLine":"echo ok"}},"cwd":home});
        let reply = guard(true, &event, home, None, &[]).1.unwrap();
        assert_eq!(reply["decision"], "deny");
        reply["reason"].as_str().unwrap().to_owned()
    };
    assert!(reason().contains("antigravity-cli/settings.json is missing, not valid agy settings"));
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"permissions":{"deny":[1]}}"#).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(reason().contains("not valid agy settings"));
    for rule in [
        r"command(regex:^(?=gh )gh api)",
        r"command(regex:^(?!(?:gh api)gh api)",
        "command(gh api",
    ] {
        let rules = json!({"permissions":{"deny":["command(git push)", rule]}});
        fs::write(&file, rules.to_string()).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            reason().ends_with("invalid deny rule #2, check its command syntax."),
            "{rule}"
        );
    }
    // Under umask 002 agy leaves mode 664. Only the login's own group may keep write.
    let gid = fs::metadata(&file).unwrap().gid();
    let other = rustix::process::getgroups().unwrap();
    let other = other.iter().map(|g| g.as_raw()).find(|g| *g != gid);
    let writable = "not valid agy settings or writable by others";
    fs::write(&file, r#"{"permissions":{"deny":["command(echo ok)"]}}"#).unwrap();
    for (mode, group) in [(0o664, Some(gid)), (0o666, Some(gid)), (0o664, other)] {
        let Some(group) = group else { continue };
        chown(&file, None, Some(group)).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
        let own = mode == 0o664 && slop_core::api::paths::private_group(group);
        let expected = if own {
            "refuses command(echo ok)"
        } else {
            writable
        };
        assert!(reason().contains(expected), "{mode:o} {group}");
    }
    if cfg!(target_os = "linux") {
        // Mode 664 with an ACL can hide a named user who may write.
        chown(&file, None, Some(gid)).unwrap();
        let entries = [
            (1, 6, !0),
            (2, 6, 4242),
            (4, 6, !0),
            (16, 6, !0),
            (32, 4, !0u32),
        ];
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, perm, id) in entries {
            acl.extend(u16::to_le_bytes(tag));
            acl.extend(u16::to_le_bytes(perm));
            acl.extend(id.to_le_bytes());
        }
        let flags = rustix::fs::XattrFlags::empty();
        rustix::fs::setxattr(&file, "system.posix_acl_access", &acl, flags).unwrap();
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o664);
        assert!(reason().contains(writable));
    }
}

// Asks the Codex and the agy guard about one command, with the rendered agy rules at home.
fn refused(cmd: &str) -> [bool; 2] {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let rules = crate::api::render(crate::api::Client::Agy, crate::rules::SOURCE).unwrap();
    fs::write(&file, rules).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    [
        json!({"tool_name":"Bash","cwd":"/","tool_input":{"command":cmd}}),
        json!({"toolCall":{"args":{"CommandLine":cmd}},"cwd":"/"}),
    ]
    .map(|event| {
        let agy = event.get("toolCall").is_some();
        let (status, reply) = guard(agy, &event, root.path(), None, &[]);
        status != 0 || reply.is_some_and(|r| r.to_string().contains("\"deny\""))
    })
}

#[test]
fn a_written_or_mailed_text_and_a_plain_read_are_no_credential_read() {
    let text = "glab api projects/1/variables\ndefaults write -g AppleLanguages x\nEOF";
    for cmd in [
        format!("cat > note.md <<'EOF'\n{text}\n"),
        format!("slop mail send --subject 'a (b)' --body-file - <<'EOF'\n{text}"),
        format!("ikarus mail send --subject 'a (b)' --body-file - <<'EOF'\n{text}"),
        "glab api projects/1/issues?search=tokenizer".into(),
        "glab api --method GET 'projects/1/issues?search=token&state=opened' --paginate".into(),
        "glab api \"projects/1/issues?search=TOKENIZER&state=opened\"".into(),
        "glab api projects/1/repository/files/keys.md/raw".into(),
        "gh api --method GET repos/o/r/pulls -F per_page=5".into(),
    ] {
        assert_eq!(refused(&cmd), [false; 2], "{cmd}");
    }
}

#[test]
fn every_other_form_is_checked_as_before() {
    let read = "glab api projects/1/variables";
    for (start, end) in [
        ("bash <<'EOF'", ""),
        ("sh <<'EOF'", ""),
        ("python3 - <<'EOF'", ""),
        ("ssh host <<'EOF'", ""),
        ("cat() { bash; }; cat > n <<'EOF'", ""),
        ("PATH=/tmp/x cat > n <<'EOF'", ""),
        ("GIT_EDITOR=sh git commit -F - <<'EOF'", ""),
        ("git -c core.editor=sh commit -F - <<'EOF'", ""),
        ("cat > >(sh) <<'EOF'", ""),
        ("cat <<'EOF' | sh", ""),
        ("cat > x.sh <<'EOF'", "bash x.sh"),
        ("cat > n <<'A' <<'EOF'\nA", ""),
        ("echo $(bash <<'EOF'", ")"),
        ("cat > n # <<'EOF'", ""),
        ("cat > n <<-'EOF'\n\tEOF", ""),
        ("cat > n <<'EO'F\nEOF", ""),
    ] {
        let cmd = format!("{start}\n{read}\nEOF\n{end}");
        assert_eq!(refused(&cmd), [true; 2], "{cmd}");
    }
    for cmd in [
        read,
        "glab api projects/1/Variables",
        "glab api projects/1/%76ariables",
        "glab api projects/1%2Fvariables",
        "glab api projects/?/variables",
        "glab api projects/1/issues?search=token&pwd",
        "glab api projects/1/:ep --placeholder ep=variables",
        "glab api 'projects/1/variables#a=1'",
        "glab api projects/1/issues -F a=token",
        "glab api --method GET projects/1/variables --method POST",
        "echo $(glab api projects/1/variables)",
        "true; glab api projects/1/variables",
        "true && glab api projects/1/variables",
        "bash -c 'glab api projects/1/variables'",
        "cat > n <<EOF\n$(glab api projects/1/variables)\nEOF",
        "cat > n <<'EOF'\nglab api projects/1/variables",
    ] {
        assert_eq!(refused(cmd), [true; 2], "{cmd}");
    }
    for args in [
        "-F a=@x",
        "-F a=5 --method POST",
        "-F a=5 -X POST",
        "-F a=5 --input b",
    ] {
        let cmd = format!("gh api --method GET repos/o/r/pulls {args}");
        assert_eq!(refused(&cmd), [false, true], "{cmd}");
    }
}
