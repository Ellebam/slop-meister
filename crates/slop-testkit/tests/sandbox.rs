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

#[test]
fn a_killed_test_leaves_no_home_after_the_next_start() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    let mock = Path::new(env!("CARGO_BIN_EXE_slop-mock"));
    if std::env::var_os("SLOP_TEST_KILLED").is_some() {
        let sandbox = Sandbox::new(mock).unwrap();
        println!("\nhome={}", sandbox.home().display());
        std::thread::sleep(std::time::Duration::from_secs(60));
        return;
    }
    let kept = Sandbox::new(mock).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_killed_test_leaves_no_home_after_the_next_start",
        ])
        .arg("--nocapture")
        .env("SLOP_TEST_KILLED", "1")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let home = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .find_map(|line| line.unwrap().strip_prefix("home=").map(str::to_owned))
        .unwrap();
    let home = Path::new(&home);
    // While its test runs, no other test takes the home.
    let _next = Sandbox::new(mock).unwrap();
    assert!(home.join("tmp").is_dir());
    child.kill().unwrap();
    child.wait().unwrap();
    let _after = Sandbox::new(mock).unwrap();
    // Another test process can be the one that removes it.
    let start = std::time::Instant::now();
    while home.exists() {
        assert!(start.elapsed().as_secs() < 10, "{} stayed", home.display());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(kept.home().join("tmp").is_dir());
}

#[test]
fn a_socket_file_alone_is_no_started_server() {
    let sandbox = Sandbox::new(Path::new(env!("CARGO_BIN_EXE_slop-mock"))).unwrap();
    let socket = sandbox.home().join("run/service.sock");
    // Nothing ever listens at this socket, so it refuses, like a server that has only bound its file.
    let bind = "socket(S, PF_UNIX, SOCK_STREAM, 0) && bind(S, sockaddr_un(shift)) or die $!";
    let mut perl = std::process::Command::new("perl");
    let bound = perl.args(["-MSocket", "-e", bind]).arg(&socket).status();
    assert!(bound.unwrap().success());
    let mut server = None;
    slop_testkit::api::wait_for_socket(&socket, std::time::Duration::from_secs(60), || {
        std::fs::remove_file(&socket).unwrap();
        server = Some(UnixListener::bind(&socket).unwrap());
        true
    });
    assert!(server.is_some());
}
