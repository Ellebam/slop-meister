use slop_testkit::Sandbox;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;

#[test]
fn mock_isolated_and_denies_unknown_calls() {
    let mock = Path::new(env!("CARGO_BIN_EXE_slop-mock"));
    let first = Sandbox::new(mock).unwrap();
    let second = Sandbox::new(mock).unwrap();
    let a = first.home().to_owned();
    assert_ne!(a, second.home());
    for dir in [a.clone(), a.join("run")] {
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    }
    let _socket = UnixListener::bind(a.join("run/service.sock")).unwrap();
    let mut command = first.command("git");
    assert!(command.get_envs().all(|(key, _)| matches!(
        key.to_str(),
        Some("PATH" | "HOME" | "XDG_STATE_HOME" | "XDG_CONFIG_HOME" | "TMPDIR" | "XDG_RUNTIME_DIR")
    )));
    let yes = command.arg("--version").output().unwrap();
    assert!(yes.status.success());
    assert_eq!(yes.stdout, b"git version 0.0.0-synthetic\n");
    let no = first.command("git").arg("unexpected").output().unwrap();
    assert_eq!(no.status.code(), Some(1));
    assert!(no.stdout.is_empty() && no.stderr.is_empty());
    assert_eq!(
        first.command("not-a-tool").output().unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    drop(first);
    assert!(!a.exists() && second.home().exists());
}
