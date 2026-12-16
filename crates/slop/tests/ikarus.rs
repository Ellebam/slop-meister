use slop_testkit::api::Sandbox;
use std::{fs, os::unix::fs::MetadataExt, path::Path, process::Stdio};
const SLOP: &str = env!("CARGO_BIN_EXE_slop");
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

#[test]
fn publish_projected_snapshot() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let dir = sandbox.home().join("state");
    let receive = |name| {
        sandbox
            .command(SLOP)
            .arg("receive")
            .arg(&dir)
            .arg(name)
            .env("SSH_ORIGINAL_COMMAND", "snapshot")
            .stdin(Stdio::from(
                fs::File::open(Path::new(ROOT).join("fixtures/ikarus/pine.json")).unwrap(),
            ))
            .output()
            .unwrap()
    };
    let out = receive("pine");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Snapshot accepted unreleased\n",
        "{out:?}"
    );
    let file = dir.join("pine.json");
    let info = file.metadata().unwrap();
    assert_eq!(info.mode() & 0o777, 0o640);
    assert_eq!(info.gid(), dir.metadata().unwrap().gid());
    let saved = fs::read_to_string(&file).unwrap();
    assert!(saved.contains("garden") && !saved.contains("omit-me"));
    assert_eq!(receive("other").stderr, b"Snapshot refused\n");
    assert!(!dir.join("other.json").exists());
    assert_eq!(fs::read_to_string(file).unwrap(), saved);
}

#[test]
fn node_sender_stream() {
    run_node("fixtures/ikarus/sender.mjs");
}

#[test]
fn receiver_reveal() {
    run_node("fixtures/ikarus/reveal.mjs");
}

fn run_node(script: &str) {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = sandbox.home().canonicalize().unwrap();
    let status = std::process::Command::new("node")
        .current_dir(ROOT)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &home)
        .env("IKARUS_TEST_BINARY", SLOP)
        .arg(script)
        .arg(SLOP)
        .arg(home.join("state"))
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn recorded_collection() {
    run_node("fixtures/ikarus/collect.mjs");
}

#[test]
fn viewer_and_receiver_reveal() {
    run_node("fixtures/ikarus/show.mjs");
}

#[test]
fn refuse_unselected_or_malformed_input_without_replacing_state() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let dir = sandbox.home().join("state");
    fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("pine.json");
    fs::write(&dest, "previous").unwrap();
    let valid = fs::read(Path::new(ROOT).join("fixtures/ikarus/pine.json")).unwrap();
    let reject = |command: &str, senders: &str, bytes: &[u8]| {
        let input = sandbox.home().join("input");
        fs::write(&input, bytes).unwrap();
        let out = sandbox
            .command(SLOP)
            .arg("receive")
            .arg(&dir)
            .arg("pine")
            .env("IKARUS_SENDERS", senders)
            .env("SSH_ORIGINAL_COMMAND", command)
            .stdin(Stdio::from(fs::File::open(input).unwrap()))
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(out.stderr, b"Snapshot refused\n");
        assert!(out.stdout.is_empty());
        assert_eq!(fs::read(&dest).unwrap(), b"previous");
    };
    reject("snapshot", "removed", &valid);
    reject("snapshot pine", "pine", &valid);
    reject("snapshot-stream", "pine", valid.trim_ascii_end());
    reject("snapshot-stream", "pine", &vec![b'x'; 512 * 1024 + 1]);
    reject("snapshot-stream", "pine", b"ShowResult bad invalid\n");
    let other = dir.join("previous");
    fs::rename(&dest, &other).unwrap();
    std::os::unix::fs::symlink(&other, &dest).unwrap();
    reject("snapshot", "pine", &valid);
    assert!(dest.is_symlink());
}
