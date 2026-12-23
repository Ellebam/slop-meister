use super::*;
use slop_core::state;
use std::os::unix::fs::{PermissionsExt, symlink};
fn release(root: &Path, bytes: &[u8]) -> String {
    let file = root.join("binary");
    fs::write(&file, bytes).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    let digest = Digest::of(&file).unwrap().as_str().to_string();
    let dir = root.join("releases").join(&digest);
    install::parents(&dir, true).unwrap();
    fs::rename(file, dir.join("slop")).unwrap();
    fs::File::open(dir)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(86400))
        .unwrap();
    digest
}

#[test]
fn a_release_stays_while_anything_can_use_it() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let paths = Paths::new(&home).unwrap();
    let root = paths.data();
    let refs = paths.state().join("launch-refs");
    for path in [&root, &paths.state(), &refs] {
        install::parents(path, true).unwrap()
    }
    let [current, previous, unused, paused, scheduled, moving] = [
        "current",
        "previous",
        "unused",
        "paused",
        "scheduled",
        "moving",
    ]
    .map(|name| release(&root, name.as_bytes()));
    for (name, digest) in [("current", &current), ("previous", &previous)] {
        symlink(format!("releases/{digest}"), root.join(name)).unwrap()
    }
    let ws = home.join("worker");
    let file = ws.join(".slopmeister-config/state.json");
    install::parents(file.parent().unwrap(), true).unwrap();
    let hooks = ws.join(".codex/hooks.json");
    install::parents(hooks.parent().unwrap(), true).unwrap();
    let saved = serde_json::json!({"worktree":ws,"release":paused,
        "previous":{"release":moving,"files":{".codex/hooks.json":["",0]}}});
    let record = refs.join("worker.json");
    state::save(&record, &serde_json::json!({"workspace":ws})).unwrap();
    let units = home.join(".config/systemd/user");
    fs::create_dir_all(&units).unwrap();
    let unit = units.join("slop-demo.service");
    fs::write(
        &unit,
        format!("ExecStart=%h/.local/share/slop/releases/{scheduled}/slop meter run\n"),
    )
    .unwrap();
    fs::set_permissions(&unit, fs::Permissions::from_mode(0o600)).unwrap();
    // An early install wrote the program file for its owner only.
    let early = root.join("releases").join(&unused).join("slop");
    let mode = |bits| fs::set_permissions(&early, fs::Permissions::from_mode(bits)).unwrap();
    mode(0o700);
    let kept = |id: &str| root.join("releases").join(id).join("slop").is_file();

    // The state is missing, then it belongs to another workspace, then a record is unreadable.
    assert!(collect(&home).is_err() && kept(&unused));
    state::save(
        &file,
        &serde_json::json!({"worktree":home,"release":paused}),
    )
    .unwrap();
    assert!(collect(&home).is_err() && kept(&unused));
    state::save(&file, &saved).unwrap();
    fs::write(&record, "{").unwrap();
    assert!(collect(&home).is_err() && kept(&unused));
    state::save(&record, &serde_json::json!({"workspace":ws})).unwrap();

    // Nobody can tell which workspaces exist when the records are lost.
    let away = refs.with_file_name("away");
    fs::rename(&refs, &away).unwrap();
    assert!(collect(&home).is_err() && kept(&unused));
    fs::rename(&away, &refs).unwrap();

    // A program file that others can write to is not the one that the install left.
    mode(0o775);
    assert!(collect(&home).is_err() && kept(&unused));
    mode(0o700);

    // A stopped write and a stopped clean-up leave these behind.
    fs::write(refs.join(".tmpQ7x2Lk"), "").unwrap();
    let empty = root.join("releases").join("a".repeat(64));
    install::parents(&empty, true).unwrap();
    // An upgrade stopped before it moved the hook file, so the hook still runs the old release.
    fs::write(&hooks, format!("releases/{moving}/slop hook guard")).unwrap();
    assert_eq!(collect(&home).unwrap(), (5, 1));
    assert!(!kept(&unused) && !empty.exists() && kept(&moving));
    fs::write(&hooks, format!("releases/{paused}/slop hook guard")).unwrap();
    assert_eq!(collect(&home).unwrap(), (4, 1));
    assert!(!kept(&moving));
    for id in [current, previous, paused, scheduled] {
        assert!(kept(&id))
    }
}
