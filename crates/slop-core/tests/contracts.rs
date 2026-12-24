use slop_core::{
    config::{Config, Source},
    hosts::{self, Part},
    ledger,
    lock::Lock,
    paths::{self, Paths},
    process,
    release::Digest,
    state,
};
use std::fs::{self, Permissions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use tempfile::tempdir;

fn private_file(path: impl AsRef<Path>, data: impl AsRef<[u8]>) {
    fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap()
        .write_all(data.as_ref())
        .unwrap();
}

#[test]
fn config_reports_each_winning_layer_and_environment_cannot_set_authority() {
    let home = tempdir().unwrap();
    let paths = Paths::new(home.path()).unwrap();
    fs::create_dir_all(paths.overlay()).unwrap();
    fs::set_permissions(paths.overlay(), Permissions::from_mode(0o700)).unwrap();
    private_file(
        paths.overlay().join("config.toml"),
        r#"
[paths]
cellar = "/overlay"
[features]
board = true
github = true
[owner]
name = "owner"
"#,
    );
    private_file(
        paths.config().join("config.toml"),
        r#"
[paths]
cellar = "/local"
[features]
board = false
[secrets]
token_path = "/private"
"#,
    );
    let local = Config::load(&paths, []).unwrap();
    assert_eq!(local.get("paths.cellar").unwrap().as_str(), Some("/local"));
    let c = Config::load(
        &paths,
        [
            ("SLOP_CELLAR", "/env"),
            ("SLOP_OWNER", "other"),
            ("SLOP_FEATURES_BOARD", "true"),
            ("SLOP_TIER", "2"),
        ],
    )
    .unwrap();
    assert_eq!(c.get("owner.name").unwrap().as_str(), Some("owner"));
    assert_eq!(c.get("features.board").unwrap().as_bool(), Some(false));
    assert!(c.get("tier").is_none());
    assert_eq!(c.get("paths.cellar").unwrap().as_str(), Some("/env"));
    assert_eq!(c.source("paths.cellar"), Some(Source::Environment));
    assert_eq!(c.source("features.board"), Some(Source::Host));
    assert_eq!(c.source("features.github"), Some(Source::Overlay));
    assert_eq!(c.source("features.core"), Some(Source::Default));
    assert_eq!(c.show("secrets.token_path"), "set");
    assert_eq!(c.show("secrets.unset"), "unset");
    assert!(!c.show("secrets").contains("private"));
    assert!(c.show("features.board").contains("false"));
    assert!(Config::load(&paths, [("SLOP_CELLAR", "relative")]).is_err());
    fs::write(
        paths.overlay().join("config.toml"),
        "[secrets]\ntoken_path='/bad'",
    )
    .unwrap();
    assert!(matches!(Config::load(&paths,[]),Err(e) if e.kind()==ErrorKind::InvalidData));
}

#[test]
fn inventory_checks_destination_bytes_permissions_and_aliases() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("inventory");
    let link = dir.path().join("hosts.json");
    assert!(hosts::read(&link, Part::Board).unwrap().is_empty());
    symlink(&file, &link).unwrap();
    assert!(hosts::read(&link, Part::Board).is_err());
    let json = r#"{"all":{"children":{"board":{"hosts":{"node-1":null}},"agent_hosts":{"hosts":{"one":{},"two":{}}}}}}"#;
    let mut bytes = json.as_bytes().to_vec();
    bytes.resize(65536, b' ');
    private_file(&file, &bytes);
    assert_eq!(hosts::read(&link, Part::Board).unwrap(), ["node-1"]);
    assert_eq!(
        hosts::read(&link, Part::AgentHosts).unwrap(),
        ["one", "two"]
    );
    bytes.push(b' ');
    fs::write(&file, bytes).unwrap();
    assert_eq!(
        hosts::read(&link, Part::Board).unwrap_err().kind(),
        ErrorKind::FileTooLarge
    );
    for bad in [
        r#"{"board":{"hosts":{"-flag":{}}}}"#,
        r#"{"board":{"hosts":{"one":{},"two":{}}}}"#,
        r#"{"board":{"children":{"sub":{}}}}"#,
        r#"{"board":{"hosts":{"node":false}}}"#,
        r#"{"board":null,"all":{"children":{"board":{}}}}"#,
    ] {
        fs::write(&file, bad).unwrap();
        assert_eq!(
            hosts::read(&file, Part::Board).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }
    fs::write(&file, "node-1\n").unwrap();
    assert_eq!(hosts::own(&file).unwrap(), "node-1");
    fs::set_permissions(&file, Permissions::from_mode(0o620)).unwrap();
    assert_eq!(
        hosts::own(&file).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        hosts::read(&file, Part::Board).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

#[test]
fn lock_is_exclusive_across_processes_and_released_on_drop() {
    if std::env::var_os("SLOP_LOCK_TEST_CHILD").is_some() {
        assert!(
            matches!(Lock::acquire(Path::new("gate")),Err(e) if e.kind()==ErrorKind::WouldBlock)
        );
        return;
    }
    let dir = tempdir().unwrap();
    let path = dir.path().join("gate");
    let guard = Lock::acquire(&path).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "lock_is_exclusive_across_processes_and_released_on_drop",
        ])
        .current_dir(dir.path())
        .env("SLOP_LOCK_TEST_CHILD", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed")
    );
    drop(guard);
    drop(Lock::acquire(&path).unwrap());
    let link = dir.path().join("link");
    symlink(&path, &link).unwrap();
    assert!(Lock::acquire(&link).is_err());
}

#[test]
fn shared_lock_coexists_blocks_exclusive_and_rejects_links() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("roster.lock");
    let first = Lock::acquire_shared(&path).unwrap();
    let second = Lock::acquire_shared(&path).unwrap();
    assert!(matches!(
        Lock::acquire(&path),
        Err(e) if e.kind() == ErrorKind::WouldBlock
    ));
    drop(first);
    assert!(matches!(
        Lock::acquire(&path),
        Err(e) if e.kind() == ErrorKind::WouldBlock
    ));
    drop(second);
    let exclusive = Lock::acquire(&path).unwrap();
    assert!(matches!(
        Lock::acquire_shared(&path),
        Err(e) if e.kind() == ErrorKind::WouldBlock
    ));
    drop(exclusive);
    let link = dir.path().join("link");
    symlink(&path, &link).unwrap();
    assert!(matches!(
        Lock::acquire_shared(&link),
        Err(e) if e.kind() != ErrorKind::WouldBlock
    ));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o660)).unwrap();
    assert!(matches!(
        Lock::acquire_shared(&path),
        Err(e) if e.kind() != ErrorKind::WouldBlock
    ));
}

#[test]
fn private_state_pins_a_digest_and_rejects_bad_or_redirected_state() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("state.json");
    let binary = dir.path().join("slop");
    fs::write(&binary, b"abc").unwrap();
    let digest = Digest::of(&binary).unwrap();
    assert_eq!(
        digest.as_str(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    state::save(&file, &digest).unwrap();
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(state::load::<Digest>(&file).unwrap(), digest);
    let expanded = Paths::new(dir.path()).unwrap().release(&digest);
    assert_eq!(
        expanded,
        dir.path()
            .join(".local/share/slop/releases")
            .join(digest.as_str())
            .join("slop")
    );
    assert_eq!(
        state::save(&file, &"a".repeat(1024 * 1024))
            .unwrap_err()
            .kind(),
        ErrorKind::FileTooLarge
    );
    assert_eq!(state::load::<Digest>(&file).unwrap(), digest);
    fs::set_permissions(&file, Permissions::from_mode(0o644)).unwrap();
    let err = state::load::<Digest>(&file).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);
    let text = format!("unsafe file mode 0644, run chmod 0600: {file:?}");
    assert_eq!(err.to_string(), text);
    let err = state::load::<Digest>(dir.path()).unwrap_err().to_string();
    assert!(err.starts_with("unsafe file type"), "{err}");
    fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
    fs::write(&file, r#""../../current""#).unwrap();
    assert_eq!(
        state::load::<Digest>(&file).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    let link = dir.path().join("link");
    symlink(&file, &link).unwrap();
    assert!(state::load::<Digest>(&link).is_err());
    assert!(state::save(&link, &digest).is_err());
    let dangling = dir.path().join("dangling");
    symlink(dir.path().join("absent"), &dangling).unwrap();
    let files = || fs::read_dir(dir.path()).unwrap().count();
    let before = files();
    assert!(state::save(&dangling, &digest).is_err());
    assert!(dangling.is_symlink() && !dangling.exists());
    assert_eq!(files(), before);
    let oversized = dir.path().join("oversized.json");
    private_file(&oversized, vec![b'x'; 1024 * 1024 + 1]);
    assert_eq!(
        state::save(&oversized, &digest).unwrap_err().kind(),
        ErrorKind::FileTooLarge
    );
}

#[test]
fn process_caps_both_streams_and_times_out_a_group_holding_pipes() {
    let mut child = Command::new("/bin/sh");
    child.args(["-c", "printf ready; printf warning >&2; sleep 20 & wait"]);
    let start = Instant::now();
    let timed = process::run(&mut child, Duration::from_millis(450), 1024).unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(timed.stdout, b"ready");
    assert_eq!(timed.stderr, b"warning");
    assert_eq!(timed.code, 124);
    for cmd in ["printf 12345", "printf 12345 >&2"] {
        let result = process::run(
            Command::new("/bin/sh").args(["-c", cmd]),
            Duration::from_secs(2),
            4,
        );
        assert_eq!(
            result.err().expect("expected output limit").kind(),
            ErrorKind::FileTooLarge
        );
    }
    let result = process::run(
        Command::new("/bin/sh").args(["-c", "printf 1234; exit 7"]),
        Duration::from_secs(2),
        4,
    )
    .unwrap();
    assert_eq!((result.stdout, result.code), (b"1234".to_vec(), 7));
}

#[test]
fn process_drains_large_concurrent_streams_and_handles_early_eof() {
    // Write 256 KiB concurrently on both stdout and stderr (> 64 KiB pipe buffer) to test backpressure.
    let out = process::run(
        Command::new("/bin/sh").args([
            "-c",
            "(dd if=/dev/zero bs=4096 count=64 2>/dev/null | tr '\\0' 'a') & \
             (dd if=/dev/zero bs=4096 count=64 2>/dev/null | tr '\\0' 'b' >&2) & \
             wait",
        ]),
        Duration::from_secs(5),
        256 * 1024,
    )
    .unwrap();
    assert_eq!(out.code, 0);
    assert_eq!(out.stdout.len(), 256 * 1024);
    assert_eq!(out.stderr.len(), 256 * 1024);
    assert!(out.stdout.iter().all(|&b| b == b'a'));
    assert!(out.stderr.iter().all(|&b| b == b'b'));

    // Close stdout early while stderr keeps writing, exercising single-fd polling.
    let single = process::run(
        Command::new("/bin/sh").args(["-c", "printf out; exec 1>&-; sleep 0.05; printf err >&2"]),
        Duration::from_secs(5),
        1024,
    )
    .unwrap();
    assert_eq!(
        (single.code, single.stdout, single.stderr),
        (0, b"out".to_vec(), b"err".to_vec())
    );

    // Close both pipes before exiting, exercising the post-EOF exit backoff path.
    let closed = process::run(
        Command::new("/bin/sh").args(["-c", "exec 1>&- 2>&-; sleep 0.05; exit 3"]),
        Duration::from_secs(5),
        1024,
    )
    .unwrap();
    assert_eq!(
        (closed.code, closed.stdout, closed.stderr),
        (3, vec![], vec![])
    );
}

#[test]
fn timeout_retains_output_after_group_exit() {
    use std::os::unix::process::CommandExt;

    if let Ok(mode) = std::env::var("SLOP_PIPE_TEST_CHILD") {
        // Keep a pipe open past the deadline without keeping the original group alive.
        drop(
            Command::new("/bin/sleep")
                .arg("1")
                .process_group(0)
                .spawn()
                .unwrap(),
        );
        eprintln!("ready");
        if mode == "signal" {
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::TERM)
                .unwrap();
        }
        return;
    }
    for mode in ["normal", "signal"] {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "timeout_retains_output_after_group_exit",
                "--nocapture",
            ])
            .env("SLOP_PIPE_TEST_CHILD", mode);
        let timed = process::run(&mut command, Duration::from_millis(400), 4096).unwrap();
        assert_eq!(timed.code, 124);
        assert_eq!(timed.stderr, b"ready\n");
    }
}

#[test]
fn descendant_cannot_keep_a_pipe_open_after_leader_exit() {
    let dir = tempdir().unwrap();
    let marker = dir.path().join("late");
    let mut command = Command::new("/bin/sh");
    command
        .current_dir(dir.path())
        .args(["-c", "(printf started; sleep 1; touch late) & exit 0"]);
    let timed = process::run(&mut command, Duration::from_millis(400), 64).unwrap();
    assert_eq!(timed.stdout, b"started");
    assert_eq!(timed.code, 124);
    std::thread::sleep(Duration::from_millis(800));
    assert!(!marker.exists());
}

#[test]
fn the_older_settings_folder_counts_only_when_it_stands_alone() {
    let home = tempdir().unwrap();
    let paths = Paths::new(home.path()).unwrap();
    let [new, old] = ["ikarus", "slop"].map(|name| home.path().join(".config").join(name));
    let used = |dir: &Path, shown: &str| {
        assert_eq!(
            (paths.config().as_path(), paths.config_shown().as_str()),
            (dir, shown)
        )
    };
    used(&new, "~/.config/ikarus");
    fs::create_dir_all(&old).unwrap();
    private_file(old.join("config.toml"), "[features]\nboard = true\n");
    used(&old, "~/.config/slop");
    let board = || {
        let config = Config::load(&paths, []).unwrap();
        config.get("features.board").and_then(|v| v.as_bool())
    };
    assert_eq!(board(), Some(true));
    fs::create_dir(&new).unwrap();
    used(&new, "~/.config/ikarus");
    assert_ne!(board(), Some(true));
    fs::remove_dir(&new).unwrap();
    // A broken link must reach the checks for unsafe folders and never bring the older settings back.
    symlink("absent", &new).unwrap();
    used(&new, "~/.config/ikarus");
    assert!(paths.overlay_root().is_err());
}

#[test]
fn empty_install_uses_home_and_rejects_bad_feature_types_without_echo() {
    let home = tempdir().unwrap();
    let paths = Paths::new(home.path()).unwrap();
    let defaults = Config::load(&paths, []).unwrap();
    assert_eq!(
        defaults.get("paths.cellar").unwrap().as_str(),
        home.path().join(".slop/cellar").to_str()
    );
    fs::create_dir_all(paths.config()).unwrap();
    let file = paths.config().join("config.toml");
    private_file(&file, b"");
    for invalid in [
        "[features]\nboard='private'",
        "[features]\nboard=['private'",
        "[paths]\ncellar=42",
    ] {
        fs::write(&file, invalid).unwrap();
        let err = Config::load(&paths, []).err().expect("invalid config");
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert!(!err.to_string().contains("private"));
    }
}

#[test]
fn inventory_rejects_nonregular_and_foreign_owned_inputs_before_parsing() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempdir().unwrap();
    let pipe = dir.path().join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        hosts::read(&pipe, Part::Board).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    let system = Path::new("/bin/sh");
    if system.metadata().unwrap().uid() != rustix::process::getuid().as_raw() {
        assert_eq!(
            hosts::read(system, Part::Board).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
    }
}

#[test]
fn a_given_text_file_loses_foreign_write_bits_and_nothing_else_does() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("body.md");
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    let set = |path: &Path, mode| fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    let refused = |path: &Path| {
        let err = paths::read_text(path, 64).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied, "{err}");
        err.to_string()
    };
    fs::write(&file, "text").unwrap();
    for (before, after) in [
        (0o666, 0o644),
        (0o664, 0o644),
        (0o622, 0o600),
        (0o600, 0o600),
        (0o440, 0o440),
    ] {
        set(&file, before);
        assert_eq!(paths::read_text(&file, 64).unwrap(), b"text");
        assert_eq!(mode(&file), after);
    }
    for before in [0o775, 0o2664] {
        set(&file, before);
        assert!(refused(&file).contains("mode"));
        assert_eq!(mode(&file), before);
    }
    set(&file, 0o666);
    assert_eq!(
        paths::read_mode(&file, 64, 0o022).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    let link = dir.path().join("link");
    symlink(&file, &link).unwrap();
    refused(&link);
    let twin = dir.path().join("twin");
    fs::hard_link(&file, &twin).unwrap();
    refused(&twin);
    assert_eq!(mode(&file), 0o666);
    fs::remove_file(&twin).unwrap();
    assert!(refused(Path::new("/etc/passwd")).contains("owner"));
    assert!(refused(dir.path()).contains("type"));
    if cfg!(target_os = "macos") {
        let done = Command::new("/bin/chmod")
            .args(["+a", "everyone allow write"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(done.success());
    } else {
        // Version 2, then owner, user 65534, group, mask and others, each with read and write.
        let mut acl = vec![2, 0, 0, 0];
        for (tag, id) in [(1, !0), (2, 65534), (4, !0), (16, !0), (32, !0)] {
            acl.extend([tag, 0, 6, 0]);
            acl.extend(u32::to_le_bytes(id));
        }
        let flags = rustix::fs::XattrFlags::empty();
        rustix::fs::setxattr(&file, "system.posix_acl_access", &acl, flags).unwrap();
    }
    refused(&file);
    assert_eq!(mode(&file), 0o666);
}

#[test]
fn workers_that_finish_together_keep_every_cost_line() {
    let dir = tempdir().unwrap();
    let row = serde_json::json!({"kind":"gate"});
    std::thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| ledger::record(dir.path(), std::slice::from_ref(&row)).unwrap());
        }
    });
    let text = fs::read_to_string(dir.path().join("cost.jsonl")).unwrap();
    assert_eq!(text, format!("{row}\n").repeat(16));
}
