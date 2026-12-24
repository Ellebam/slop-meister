use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let home = root.join("home");
    let dist = root.join("dist");
    fs::create_dir_all(dist.join("claude/skills/demo")).unwrap();
    fs::write(dist.join("claude/skills/demo/SKILL.md"), "skill").unwrap();
    fs::write(dist.join("claude/CLAUDE.md"), "shared").unwrap();
    for bot in ["Dispatcher", "Build | Manager"] {
        let dir = home.join(".orca/bots").join(bot);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("bot.json"), "{}").unwrap();
    }
    (temp, home, dist)
}

#[test]
fn op_tracks_current_and_preserves_unrecognized_entries() {
    let (_temp, home, dist) = workspace();
    let root = Paths::new(&home).unwrap().data();
    let alias = home.join(OP);
    let apply =
        |preview| apply_selection(&home, &dist, preview, None, None, &[Path::new(OP)], false);
    assert!(apply(true).is_err());
    for data in ["first", "second"] {
        let release = Path::new("releases").join(slop_core::api::hex::sha256(data));
        let bin = root.join(&release).join("slop");
        atomic(&bin, data.as_bytes(), None).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        if data == "second" {
            fs::remove_file(root.join("current")).unwrap();
        }
        symlink(release, root.join("current")).unwrap();
        if data == "first" {
            assert_eq!(apply(true).unwrap(), "link .local/bin/op");
            assert!(!alias.is_symlink());
            install(&home, &dist, false, None, None).unwrap();
        }
        assert_eq!(fs::read_to_string(&alias).unwrap(), data);
        assert_eq!(apply(false).unwrap(), "no changes");
    }
    install(&home, &dist, false, None, Some(OP)).unwrap();
    assert!(!alias.is_symlink());
    fs::write(&alias, "foreign").unwrap();
    assert_eq!(apply(false).unwrap(), "preserve foreign .local/bin/op");
    assert_eq!(fs::read_to_string(&alias).unwrap(), "foreign");
    fs::remove_file(&alias).unwrap();
    symlink("other", &alias).unwrap();
    assert_eq!(apply(false).unwrap(), "preserve foreign .local/bin/op");
    assert_eq!(fs::read_link(alias).unwrap(), Path::new("other"));
}

#[test]
fn preview_move_and_remove_only_owned_links() {
    let (_temp, home, dist) = workspace();
    let link = home.join(".orca/bots/Dispatcher/skills/demo");
    let other = home.join(".orca/bots/Build | Manager/skills/demo");
    let apply = |preview| install(&home, &dist, preview, None, None);
    assert!(
        apply(true)
            .unwrap()
            .contains("link .orca/bots/Dispatcher/skills/demo")
    );
    assert!(!home.join(".local").exists());
    apply(false).unwrap();
    let file = home.join(".local/state/slop/install.json");
    let saved = file.metadata().unwrap();
    assert_eq!(saved.mode() & 0o777, 0o600);
    assert_eq!(apply(false).unwrap(), "no changes");
    assert_eq!(file.metadata().unwrap().ino(), saved.ino());
    fs::remove_file(&other).unwrap();
    symlink("user", &other).unwrap();
    let moved = home.join("moved");
    fs::rename(dist.join("claude/skills"), &moved).unwrap();
    assert!(
        apply(false)
            .unwrap_err()
            .to_string()
            .contains("missing skill inventory")
    );
    assert!(link.is_symlink());
    let config = home.join(".config/slop/config.toml");
    atomic(&config, b"[paths]\nskills='~/moved'\n", None).unwrap();
    apply(false).unwrap();
    assert_eq!(fs::read_link(&link).unwrap(), moved.join("demo"));
    fs::rename(moved.join("demo"), home.join("retired")).unwrap();
    apply(false).unwrap();
    assert!(!link.is_symlink());
    assert_eq!(fs::read_link(other).unwrap(), Path::new("user"));
}

#[test]
fn reset_and_rollback_preserve_user_data() {
    let (_temp, home, dist) = workspace();
    let name = ".claude/CLAUDE.md";
    let file = home.join(name);
    atomic(&file, b"private sentinel", None).unwrap();
    let preview = install(&home, &dist, true, None, None).unwrap();
    assert!(!preview.contains("sentinel"));
    install(&home, &dist, false, None, None).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"private sentinel");
    install(&home, &dist, false, Some(name), None).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"shared");
    install(&home, &dist, false, None, Some(name)).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"private sentinel");
    install(&home, &dist, false, None, None).unwrap();
    assert!(atomic(&file, b"replace", Some(b"old")).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"private sentinel");
}

#[test]
fn unsafe_bot_parent_stops_before_writing() {
    let (_temp, home, dist) = workspace();
    symlink(&dist, home.join(".orca/bots/Dispatcher/skills")).unwrap();
    let error = install(&home, &dist, false, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unsafe parent directory")
            && error.ends_with(".orca/bots/Dispatcher/skills"),
        "{error}"
    );
    assert!(!home.join(".claude/CLAUDE.md").exists());
}

#[test]
fn interrupted_skill_creation_recovers_only_a_literal_match() {
    let (_temp, home, dist) = workspace();
    let dir = home.join(".orca/bots/Dispatcher/skills");
    let link = dir.join("demo");
    let target = dist.join("claude/skills/demo");
    let file = home.join(".local/state/slop/install.json");
    parents(&dir, true).unwrap();
    symlink(&target, &link).unwrap();
    let meta = link.symlink_metadata().unwrap();
    let state = State {
        pending: Some((link.clone(), target.clone(), meta.dev(), meta.ino())),
        ..Default::default()
    };
    atomic(&file, &serde_json::to_vec(&state).unwrap(), None).unwrap();
    install(&home, &dist, false, None, None).unwrap();
    let saved: State = serde_json::from_slice(&read(&file, true).unwrap()).unwrap();
    assert_eq!(saved.links.get(&link), Some(&target));
    assert!(saved.pending.is_none());
}

#[test]
fn same_target_from_another_writer_is_never_adopted() {
    let (_temp, home, dist) = workspace();
    let dir = home.join(".orca/bots/Dispatcher/skills");
    let link = dir.join("demo");
    let target = dist.join("claude/skills/demo");
    let file = home.join(".local/state/slop/install.json");
    parents(&dir, true).unwrap();
    symlink(&target, &link).unwrap();
    let state = State {
        pending: Some((link.clone(), target, 0, 0)),
        ..Default::default()
    };
    atomic(&file, &serde_json::to_vec(&state).unwrap(), None).unwrap();
    install(&home, &dist, false, None, None).unwrap();
    let saved: State = serde_json::from_slice(&read(&file, true).unwrap()).unwrap();
    assert!(!saved.links.contains_key(&link));
    assert!(link.is_symlink());
}

#[test]
fn refuse_an_altered_backup_and_invalid_selection() {
    let (_temp, home, dist) = workspace();
    let name = ".claude/CLAUDE.md";
    let target = home.join(name);
    atomic(&target, b"old", None).unwrap();
    assert!(
        apply_selection(
            &home,
            &dist,
            false,
            None,
            None,
            &[Path::new(name), Path::new("../bad")],
            false
        )
        .is_err()
    );
    assert_eq!(fs::read(&target).unwrap(), b"old");
    install(&home, &dist, false, Some(name), None).unwrap();
    let backup = fs::read_dir(home.join(".local/state/slop/backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(backup, b"tamper").unwrap();
    assert!(
        install(&home, &dist, false, None, Some(name))
            .unwrap_err()
            .to_string()
            .contains("integrity")
    );
    assert_eq!(fs::read(target).unwrap(), b"shared");
}

#[test]
fn proof_bot_selection_never_installs_other_targets() {
    let (_temp, home, dist) = workspace();
    let dir = Path::new(".orca/bots/Build | Manager/skills");
    let run = || apply_selection(&home, &dist, false, None, None, &[dir], false);
    run().unwrap();
    let link = home.join(dir).join("demo");
    assert!(link.join("SKILL.md").is_file());
    assert!(!home.join(".orca/bots/Dispatcher/skills").exists());
    assert!(!home.join(".claude").exists());
    let moved = home.join("moved");
    fs::rename(&dist, &moved).unwrap();
    apply_selection(&home, &moved, false, None, None, &[dir], false).unwrap();
    assert_eq!(
        fs::read_link(&link).unwrap(),
        moved.join("claude/skills/demo")
    );
    fs::rename(moved.join("claude/skills/demo"), home.join("retired")).unwrap();
    apply_selection(&home, &moved, false, None, None, &[dir], false).unwrap();
    assert!(!link.is_symlink());
}

#[test]
fn reset_preserves_owner_settings_and_does_not_register_hooks() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let dist = home.join("dist");
    let source = dist.join("codex/config.toml");
    atomic(
        &source,
        b"[features]\nmemories=false\nomit_skill_descriptions=false",
        None,
    )
    .unwrap();
    let name = ".codex/config.toml";
    let config = home.join(name);
    let initial = b"model='custom'\n[features]\nother=true\nmemories = true # keep note";
    atomic(&config, initial, None).unwrap();
    install(&home, &dist, false, Some(name), None).unwrap();
    assert!(
        fs::read_to_string(&config)
            .unwrap()
            .ends_with("memories = false # keep note")
    );
    let after = crate::render::table(&config).unwrap();
    assert_eq!(after["model"].as_str(), Some("custom"));
    assert_eq!(after["features"]["other"].as_bool(), Some(true));
    assert_eq!(after["features"]["memories"].as_bool(), Some(false));
    assert_eq!(
        after["features"]["omit_skill_descriptions"].as_bool(),
        Some(false)
    );
    assert!(!home.join(".codex/hooks.json").exists());
    install(&home, &dist, false, None, Some(name)).unwrap();
    assert_eq!(fs::read(&config).unwrap(), initial);
}

#[test]
fn empty_home_matches_shipped_jobs_and_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let root = home.join("stage");
    let dist = crate::render::test_dist(&root);
    let paths = Paths::new(&home).unwrap();
    atomic(&paths.config().join("host"), b"mac", None).unwrap();
    atomic(
        &paths.overlay().join("slop/bots.toml"),
        include_bytes!("../../../../examples/bots.toml"),
        None,
    )
    .unwrap();
    for name in ["Dispatcher", "Lead"] {
        let dir = home.join(".orca/bots").join(name.to_lowercase());
        atomic(
            &dir.join("bot.json"),
            format!(r#"{{"name":"{name}","skillProjects":[]}}"#).as_bytes(),
            None,
        )
        .unwrap();
    }
    install(&home, &dist, false, None, None).unwrap();
    for name in ["dispatcher", "lead"] {
        let dir = home.join(".orca/bots").join(name);
        assert_eq!(
            fs::read(dir.join("SOUL.md")).unwrap(),
            fs::read(dist.join(format!("orca/bots/{name}/SOUL.md"))).unwrap()
        );
        let mut expected: serde_json::Value = serde_json::from_slice(
            &fs::read(dist.join("claude/bots/bot-settings.json.tmpl")).unwrap(),
        )
        .unwrap();
        let deny = expected["permissions"]["deny"].as_array_mut().unwrap();
        for folder in [".claude/service-actions", ".slop"] {
            deny.push(serde_json::json!(format!(
                "Edit(/$HOME/.orca/bots/{name}/{folder}/**)"
            )));
        }
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                &fs::read(dir.join(".claude/settings.json")).unwrap()
            )
            .unwrap(),
            serde_json::from_str::<serde_json::Value>(
                &expected
                    .to_string()
                    .replace("$HOME", home.to_str().unwrap())
            )
            .unwrap()
        );
        assert!(dir.join("skills/launch-agent/SKILL.md").is_file());
    }
    for file in ["bot-housekeeping-hook.sh", "notes-after-compaction.sh"] {
        let hook = home.join(".claude").join(file);
        assert_eq!(
            fs::read(&hook).unwrap(),
            fs::read(root.join("plots/home/claude").join(file)).unwrap()
        );
        assert_ne!(hook.metadata().unwrap().mode() & 0o100, 0);
    }
    let stub = home.join(".local/bin/slop");
    fs::create_dir_all(stub.parent().unwrap()).unwrap();
    slop_testkit::api::write_program(
        &stub,
        r#"#!/bin/sh
echo "$*" >>"$HOME/called"
if [ "$1" = redispatch ]; then
  echo '{"action":"protected"}'
  exit 1
fi
"#,
        0o700,
    );
    let job = home.join(".orca/bots/lead");
    atomic(
        &job.join(".slopmeister-tmp/worker-watch/roster.json"),
        b"{}",
        None,
    )
    .unwrap();
    for mode in ["watch", "compact"] {
        let out = std::process::Command::new(home.join(".claude/bot-housekeeping-hook.sh"))
            .env_clear()
            .env("HOME", &home)
            .current_dir(&job)
            .arg(mode)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).contains("Bot compaction count passed the limit"),
            mode == "compact"
        );
    }
    assert_eq!(
        fs::read_to_string(home.join("called")).unwrap(),
        format!(
            "worker watch-ensure\nredispatch bot --workspace {}\n",
            job.display()
        )
    );
    assert_eq!(
        install(&home, &dist, true, None, None).unwrap(),
        "no changes"
    );
}

#[test]
fn bot_template_denies_survive_plot_permissions() {
    let (_temp, home, dist) = workspace();
    let paths = Paths::new(&home).unwrap();
    atomic(&paths.config().join("host"), b"mac", None).unwrap();
    let overlay = paths.overlay();
    atomic(
        &overlay.join("bots.toml"),
        br#"version=1
global="rules.md"
shared="rules.md"
[[bots]]
name="Dispatcher"
host="mac"
role="manager"
plots=["shop"]
skills=[]
tool="claude"
model="default"
job="rules.md"
"#,
        None,
    )
    .unwrap();
    atomic(&overlay.join("rules.md"), b"rules", None).unwrap();
    atomic(
        &overlay.join("plots/shop/plot.toml"),
        b"[target]\nservice_actions=['jira-read']",
        None,
    )
    .unwrap();
    let public = crate::render::test_dist(&home.join("stage"));
    atomic(
        &dist.join("claude/settings.json"),
        &fs::read(public.join("claude/settings.json")).unwrap(),
        None,
    )
    .unwrap();
    let template = fs::read_to_string(public.join("claude/bots/bot-settings.json.tmpl"))
        .unwrap()
        .replace(
            r#""deny": ["#,
            r#""deny": ["Bash(* bot item set --ask*)","Bash(* bot item set * --ask*)","#,
        );
    atomic(
        &dist.join("claude/bots/bot-settings.json.tmpl"),
        template.as_bytes(),
        None,
    )
    .unwrap();
    let target = ".orca/bots/Dispatcher/.claude/settings.json";
    install(&home, &dist, false, Some(target), None).unwrap();
    let output = fs::read_to_string(home.join(target)).unwrap();
    for guard in [
        "Bash(* bot item set --ask*)",
        "Bash(* bot item set * --ask*)",
        "Dispatcher/.claude/service-actions/**)",
    ] {
        assert!(output.contains(guard), "lost {guard}");
    }
}

#[test]
fn preview_checks_snapshot_and_manifest_ownership() {
    let (_temp, home, _) = workspace();
    let mut session = Install {
        file: home.join("unused"),
        home: home.clone(),
        state: State::default(),
        preview: true,
        ask_souls: false,
        changes: vec![],
        actions: vec![],
        detail: Some(0),
    };
    for name in [
        ".claude/settings.json",
        ".orca/bots/Dispatcher/.slop/bot.json",
    ] {
        let path = home.join(name);
        atomic(&path, b"{}", None).unwrap();
        let before = Snapshot::inspect(&path).unwrap();
        fs::write(&path, br#"{"changed":true}"#).unwrap();
        let error = session
            .plan_file(path, before, b"{}".to_vec(), false)
            .unwrap_err();
        assert!(error.to_string().contains("changed"));
        assert!(session.changes.is_empty() && session.actions.is_empty());
    }
    let path = home.join(".orca/bots/Dispatcher/.slop/bot.json");
    let old = "a".repeat(64);
    let new = "b".repeat(64);
    let profile = |value: &str| {
        serde_json::json!({"release":value, "manifest":value})
            .to_string()
            .into_bytes()
    };
    let edited = "c".repeat(64);
    for (value, managed) in [(&old, false), (&old, true), (&edited, false)] {
        fs::write(&path, profile(value)).unwrap();
        let before = Snapshot::inspect(&path).unwrap();
        if managed {
            session
                .state
                .files
                .insert(path.clone(), Sha256::digest(profile(&old)).to_vec());
        }
        session
            .plan_file(path.clone(), before, profile(&new), false)
            .unwrap();
        let output = session.changes.join("\n");
        assert_eq!(output.contains(value), managed);
        for field in ["release", "manifest"] {
            let from = if managed { &old } else { "[redacted]" };
            assert!(output.contains(&format!("modified {field}: {from} -> {new}")));
        }
        session.changes.clear();
    }
}

#[test]
fn release_only() {
    let release = |c: &str| {
        serde_json::json!({"release":c.repeat(64),"actions":{"private":"unchanged"}}).to_string()
    };
    let mut lines = vec![];
    diff::summary(
        true,
        true,
        release("a").as_bytes(),
        release("b").as_bytes(),
        &mut lines,
        &mut 0,
    );
    assert_eq!(
        lines,
        [format!(
            "  modified release: {} -> {}",
            "a".repeat(64),
            "b".repeat(64)
        )]
    );
}

#[test]
fn permission_changes() {
    let old = br#"{"permissions":{"allow":["Read","Glob"],"deny":["Edit","Read(/SENTINEL)"]},"autoMemoryEnabled":true}"#;
    let new = br#"{"permissions":{"allow":["Write","Glob"],"deny":["Bash(git push *)","Bash(echo SENTINEL)"]},"autoMemoryEnabled":false,"/SENTINEL":{"release":"SENTINEL"},"env":{"SENTINEL":true}}"#;
    let mut lines = vec![];
    diff::summary(false, false, old, new, &mut lines, &mut 0);
    let output = lines.join("\n");
    for expected in [
        "removed permissions.allow: Read",
        "added permissions.allow: Write",
        "removed permissions.deny: Edit",
        "added permissions.deny: Bash(git push *)",
        "modified autoMemoryEnabled: true -> false",
        "added permissions.deny: [redacted]",
        "removed permissions.deny: [redacted]",
        "added [redacted]",
    ] {
        assert!(output.contains(expected), "{expected} in {output}");
    }
    assert!(!output.contains("SENTINEL") && !output.contains("Glob"));
}

#[test]
fn agy_merge_refuses_a_deny_the_guard_cannot_evaluate() {
    let home = std::path::Path::new("/example");
    let path = std::path::Path::new(".gemini/antigravity-cli/settings.json");
    let source = br#"{"permissions":{"deny":["command(git push)"]}}"#;
    let old = br#"{"permissions":{"deny":["command(regex:^(?=gh )gh api)"]}}"#;
    let error = super::settings::merge(home, path, source, Some(old)).unwrap_err();
    assert!(
        error
            .to_string()
            .ends_with("invalid deny rule #1, check its command syntax"),
        "{error}"
    );
    assert!(super::settings::merge(home, path, source, None).is_ok());
    // A rule of an old build is named with its own file and number, not with those of the home file.
    let build =
        br#"{"permissions":{"deny":["command(git push)","command(regex:^(?=gh )gh api)"]}}"#;
    let held = br#"{"permissions":{"deny":["command(a)","command(b)"]}}"#;
    let error = super::settings::merge(home, path, build, Some(held)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "dist/agy/settings.json of this build has invalid deny rule #2. In a checkout run ikarus render again, or run the command in ~/.local/share/slop/current"
    );
}

#[test]
fn agy_install_names_settings_file_on_malformed_deny_list_and_keeps_file_unchanged() {
    let (_temp, home, dist) = workspace();
    let target = home.join(".gemini/antigravity-cli/settings.json");
    atomic(
        &dist.join("agy/settings.json"),
        br#"{"permissions":{"deny":["command(git push)"]}}"#,
        None,
    )
    .unwrap();
    for bad in [
        br#"{"permissions":{"deny":[1]}}"#.as_slice(),
        br#"{"permissions":{"deny":"command(git push)"}}"#.as_slice(),
        b"{not json".as_slice(),
    ] {
        atomic(&target, bad, existing(&target).unwrap().as_deref()).unwrap();
        let error = install(&home, &dist, false, None, None).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("~/.gemini/antigravity-cli/settings.json"),
            "expected file name in error for {}: {error}",
            String::from_utf8_lossy(bad)
        );
        assert_eq!(fs::read(&target).unwrap(), bad);
    }
}

#[test]
fn an_old_home_keeps_its_guarded_actions_under_the_new_name() {
    let merge = |held: Option<&[u8]>| -> serde_json::Value {
        let source = br#"{"autoMode":{"soft_deny":["Ikarus guarded actions: new"]}}"#;
        let path = Path::new(".claude/settings.json");
        let bytes = super::settings::merge(Path::new("/home/x"), path, source, held).unwrap();
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["autoMode"]["soft_deny"]
            .clone()
    };
    let held = br#"{"autoMode":{"soft_deny":["mine","Slopmeister guarded actions: older","Slopmeister guarded actions: new","about Slopmeister"]}}"#;
    assert_eq!(
        merge(Some(held)),
        serde_json::json!([
            "mine",
            "Ikarus guarded actions: older",
            "Ikarus guarded actions: new",
            "about Slopmeister"
        ])
    );
    assert_eq!(
        merge(None),
        serde_json::json!(["Ikarus guarded actions: new"])
    );
}

#[test]
fn an_old_home_shows_its_codex_rules_once_under_the_new_name() {
    let rule = |words: &str, decision: &str, name: &str| {
        format!(
            "prefix_rule(pattern={words}, decision=\"{decision}\", justification=\"{name} baseline\")\n"
        )
    };
    let read = r#"["op", "read"]"#;
    let new = rule(read, "forbidden", "Ikarus");
    let merge = |held: &str| {
        let path = Path::new(".codex/rules/permissions.rules");
        let old = Some(held.as_bytes());
        let bytes = super::settings::merge(Path::new("/home/x"), path, new.as_bytes(), old);
        String::from_utf8(bytes.unwrap()).unwrap()
    };
    let own = "# mine\n";
    let held = format!("{own}{}{own}", rule(read, "forbidden", "Slopmeister"));
    let renamed = format!("{own}{new}{own}");
    assert_eq!(merge(&held), renamed);
    assert_eq!(merge(&renamed), renamed);
    // A rule that differs in more than the name is not ours to change.
    for other in [
        rule(read, "allow", "Slopmeister"),
        rule(r#"["op"]"#, "forbidden", "Slopmeister"),
        rule(read, "forbidden", "About Slopmeister"),
    ] {
        assert_eq!(merge(&other), format!("{other}{new}"));
    }
}
