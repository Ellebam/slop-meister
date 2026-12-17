use super::*;
use slop_core::{lock::Lock, state};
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
fn keep_all_until_every_reference_is_proven() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let paths = Paths::new(&home).unwrap();
    let root = paths.data();
    let dir = paths.state();
    let refs = dir.join("launch-refs");
    for path in [&root, &dir, &refs] {
        install::parents(path, true).unwrap()
    }
    let current = release(&root, b"active");
    let previous = release(&root, b"previous");
    let unused = release(&root, b"unused");
    let paused = release(&root, b"paused");
    let scheduled = release(&root, b"scheduled");
    for (name, digest) in [("current", &current), ("previous", &previous)] {
        symlink(format!("releases/{digest}"), root.join(name)).unwrap()
    }
    let ws = home.join("worker");
    fs::create_dir(&ws).unwrap();
    let meta = ws.symlink_metadata().unwrap();
    use std::os::unix::fs::MetadataExt;
    let key = reference(&ws, meta.dev(), meta.ino());
    let file = refs.join(&key);
    state::save(&file,&serde_json::json!({"version":1,"workspace":ws,"dev":meta.dev(),"ino":meta.ino(),"release":paused})).unwrap();
    let units = home.join(".config/systemd/user");
    fs::create_dir_all(&units).unwrap();
    fs::write(
        units.join("slop-demo.service"),
        format!("ExecStart=%h/.local/share/slop/releases/{scheduled}/slop meter run\n"),
    )
    .unwrap();
    fs::set_permissions(
        units.join("slop-demo.service"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let check = || assert!(root.join("releases").join(&unused).exists());
    let _ = collect(&home);
    check();
    state::save(
        &dir.join("launch-index.json"),
        &serde_json::json!({"version":1,"refs":{(key):paused}}),
    )
    .unwrap();
    let lock = Lock::acquire(&dir.join("launch-index.lock")).unwrap();
    let _ = collect(&home);
    check();
    drop(lock);
    fs::rename(&file, dir.join("missing")).unwrap();
    let _ = collect(&home);
    check();
    fs::rename(dir.join("missing"), &file).unwrap();
    symlink(&file, refs.join("unsafe")).unwrap();
    let _ = collect(&home);
    check();
    fs::remove_file(refs.join("unsafe")).unwrap();
    let original = home.join("paused-workspace");
    fs::rename(&ws, &original).unwrap();
    fs::create_dir(&ws).unwrap();
    let report = collect(&home).unwrap();
    assert!(report.contains("removed 0"), "{report}");
    check();
    fs::remove_dir(&ws).unwrap();
    fs::rename(original, &ws).unwrap();
    let report = collect(&home).unwrap();
    assert!(report.contains("removed 1"), "{report}");
    for id in [current, previous, paused, scheduled] {
        assert!(root.join("releases").join(id).join("slop").is_file())
    }
    assert!(!root.join("releases").join(unused).exists());
}
