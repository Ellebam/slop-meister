use super::*;
use serde_json::{Value, json};
use slop_core::api::{paths::Paths, release::Digest, state};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn launch_preflight_and_installed_replay() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let home = temp.path().canonicalize().unwrap();
    let paths = Paths::new(&home).unwrap();
    let digest = Digest::try_from(crate::workspace::hash(b"pinned")).unwrap();
    let exe = paths.release(&digest);
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, "pinned").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    symlink(
        exe.parent().unwrap().strip_prefix(paths.data()).unwrap(),
        paths.data().join("current"),
    )
    .unwrap();
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    for tool in ["codex", "claude"] {
        symlink("/usr/bin/true", bin.join(tool)).unwrap();
    }
    let ws = home.join(".slop/sessions/slopmeister-test");
    let test = std::env::current_exe().unwrap();
    let run = |mode: &str| {
        let mut child = Command::new(&test)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env(
                "PLOT_DECLARATIONS",
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plots"),
            )
            .env("PLOT_SESSION_ORCA", "/nonexistent-fixture")
            .env("SESSION_CASE", mode)
            .args(["--exact", "launch::tests::inside_guest", "--nocapture"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"Mode: freeform\n\nCheck it.\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let config = home.join(".config/slopmeister");
    fs::create_dir_all(&config).unwrap();
    let file = config.join("models.toml");
    fs::write(
        &file,
        "[pause.codex]\nreason='weekly limit'\nuntil=2099-01-01T12:00:00+01:00",
    )
    .unwrap();
    run("paused");
    assert!(!ws.exists());
    fs::write(
        file,
        "[pause.claude]\nreason='quota'\nuntil=2099-01-01T00:00:00Z",
    )
    .unwrap();
    run("preflight");
    assert!(!ws.exists());
    run("launch");
    let saved: Value = state::load(&ws.join(".slopmeister-config/state.json")).unwrap();
    assert_eq!(saved["release"], json!(digest));
    assert_eq!(saved["task"], "slopmeister-test");
    assert_eq!(saved["run"], "worker");
    assert_eq!(saved["commit"], "-");
    assert_eq!(fs::read(ws.join("slopmeister-test-NOTES.md")).unwrap(), b"");
    run("verify");
    symlink("/usr/bin/true", bin.join("lsof")).unwrap();
    run("resume");
    fs::write(ws.join("AGENTS.md"), "drift").unwrap();
    run("drift");
}

#[test]
fn inside_guest() {
    let Ok(mode) = std::env::var("SESSION_CASE") else {
        return;
    };
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    let ws = home.join(".slop/sessions/slopmeister-test");
    if mode == "resume" {
        let session = "00000000-0000-4000-8000-000000000001";
        let task = "slopmeister-test";
        let file = crate::meter::identity::path(&ws).unwrap();
        pin::ensure(file.parent().unwrap()).unwrap();
        state::save(&file,&json!({"version":1,"state":"confirmed","task":task,"workspace":ws,"tool":"claude","session_id":session})).unwrap();
        assert!(crate::account::check_resume(&ws, session).is_err());
        let marker = file.with_extension("stopped");
        state::save(
            &marker,
            &json!({"version":1,"task":task,"workspace":ws,"session_id":session}),
        )
        .unwrap();
        assert!(crate::account::check_resume(&ws, "wrong").is_err());
        crate::account::check_resume(&ws, session).unwrap();
        assert!(crate::account::delivered(&ws, "wrong").is_err());
        assert!(marker.is_file());
        crate::account::delivered(&ws, session).unwrap();
        assert!(crate::account::check_resume(&ws, session).is_err());
        return;
    }
    if mode == "verify" {
        crate::workspace::verify(&ws).unwrap();
        return;
    }
    if mode == "drift" {
        assert!(
            crate::workspace::verify(&ws)
                .unwrap_err()
                .contains("changed")
        );
        return;
    }
    let mut flags = BTreeMap::from([("directory".into(), vec![])]);
    if matches!(mode.as_str(), "preflight" | "paused") {
        flags.insert("preflight".into(), vec![]);
    }
    let options = Options {
        repo: None,
        plot: "slopmeister".into(),
        name: "slopmeister-test".into(),
        slot: false,
        flags,
        native: vec![],
    };
    let result = execute(
        &options,
        |_, _| {
            Ok(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../dist")
                .canonicalize()
                .unwrap())
        },
        None,
        None,
    );
    if mode == "paused" {
        let error = result.unwrap_err();
        assert!(
            error.contains("codex is paused until 2099-01-01T12:00:00+01:00")
                && error.contains("weekly limit"),
            "{error}"
        );
    } else if mode == "preflight" {
        assert_eq!(result.unwrap()["preflight"], true);
    } else {
        assert!(result.unwrap_err().contains("Orca"));
    }
}

#[test]
fn expiry_is_exclusive_and_invalid_entries_block_other_tools() {
    use time::OffsetDateTime;
    let end = OffsetDateTime::from_unix_timestamp(0).unwrap();
    let pause = "[pause.claude]\nreason='quota'\nuntil=1970-01-01T01:00:00+01:00";
    assert!(models::parse(pause, "claude", end).is_ok());
    assert!(models::parse(pause, "claude", end - time::Duration::SECOND).is_err());
    for invalid in [
        format!("{pause}\nextra=1"),
        pause.replace("+01:00", ""),
        pause.replace("quota", " "),
        pause.replace("claude", "unknown"),
    ] {
        assert!(models::parse(&invalid, "codex", end).is_err(), "{invalid}");
    }
}
