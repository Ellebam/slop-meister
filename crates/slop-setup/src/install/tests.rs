use super::*;
use std::os::unix::fs::symlink;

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
    assert!(
        install(&home, &dist, false, None, None)
            .unwrap_err()
            .to_string()
            .contains("unsafe parent")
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
            &[Path::new(name), Path::new("../bad")]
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
    let run = || apply_selection(&home, &dist, false, None, None, &[dir]);
    run().unwrap();
    let link = home.join(dir).join("demo");
    assert!(link.join("SKILL.md").is_file());
    assert!(!home.join(".orca/bots/Dispatcher/skills").exists());
    assert!(!home.join(".claude").exists());
    let moved = home.join("moved");
    fs::rename(&dist, &moved).unwrap();
    apply_selection(&home, &moved, false, None, None, &[dir]).unwrap();
    assert_eq!(
        fs::read_link(&link).unwrap(),
        moved.join("claude/skills/demo")
    );
    fs::rename(moved.join("claude/skills/demo"), home.join("retired")).unwrap();
    apply_selection(&home, &moved, false, None, None, &[dir]).unwrap();
    assert!(!link.is_symlink());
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
    assert!(!home.join(".codex/hooks.json").exists());
    install(&home, &dist, false, None, Some(name)).unwrap();
    assert_eq!(fs::read(&config).unwrap(), initial);
}
