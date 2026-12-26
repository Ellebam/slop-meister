use super::*;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;
#[test]
fn adoption_only_writes_reviewed_config() {
    let t = Setup::new();
    let home = &t.home;
    let old = home.join(".config/slopmeister");
    let cfg = home.join(".config/ikarus");
    let vault = home.join(".slopmeister/vault");
    let sessions = home.join(".slopmeister/sessions");
    let history = home.join(".vault-git/obsidian.git");
    for dir in [&sessions, &history.join("objects"), &history.join("refs")] {
        fs::create_dir_all(dir).unwrap();
    }
    put(history.join("HEAD"), "ref: refs/heads/main\n");
    put(vault.join("notes.md"), "keep me");
    let hosts = old.join("hosts.json");
    put(
        &hosts,
        r#"{"agent_hosts":{"hosts":{"sample":{}}},"board":{"hosts":{"relay":{}}}}"#,
    );
    put(old.join("board.json"), r#"{"mode":"remote"}"#);
    put(old.join("host"), "other");
    let headless = ["onboard", "--adopt-existing", "--headless"];
    t.check(&headless, "unknown");
    put(old.join("host"), "sample\n");
    for (flag, value) in [("--step", "install"), ("--bot", "Example=shop")] {
        t.check(&[&headless[..], &[flag, value]].concat(), flag);
    }
    t.check(&headless[..2], "--headless");
    fs::remove_dir(&sessions).unwrap();
    t.check(&headless, "sessions");
    fs::create_dir(&sessions).unwrap();
    fs::rename(&hosts, old.join("missing")).unwrap();
    t.check(&headless, "incomplete board");
    fs::rename(old.join("missing"), &hosts).unwrap();
    let before = snapshot(home);
    let interactive = |answer: &str| {
        let mut cmd = t.cmd("script");
        if cfg!(target_os = "macos") {
            cmd.args(["-q", "/dev/null"]).arg(&t.slop);
            cmd.args(["onboard", "--adopt-existing"]);
        } else {
            cmd.env("SLOP", &t.slop).args([
                "-qc",
                r#""$SLOP" onboard --adopt-existing"#,
                "/dev/null",
            ]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Answer the visible prompt. BSD script drops queued input when its stdin closes, so keep it open.
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (send, chunks) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(n @ 1..) = stdout.read(&mut chunk) {
                send.send(chunk[..n].to_vec()).unwrap();
            }
        });
        let (mut output, mut answered) = (vec![], false);
        loop {
            match chunks.recv_timeout(Duration::from_secs(60)) {
                Ok(chunk) => output.extend(chunk),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    panic!(
                        "no known prompt and no end: {}",
                        String::from_utf8_lossy(&output)
                    );
                }
            }
            if !answered && output.windows(5).any(|w| w == b"[y/N]") {
                stdin.write_all(answer.as_bytes()).unwrap();
                answered = true;
            }
        }
        let output = String::from_utf8(output).unwrap();
        let out = child.wait_with_output().unwrap();
        // BSD script returns the status of the command, which declines here.
        assert!(cfg!(target_os = "macos") || out.status.success(), "{out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("SYNTHETIC_99"));
        assert!(
            output.contains("sample") && output.contains(&format!("Mainframe {}", vault.display())),
            "{output}"
        );
        output
    };
    assert!(interactive("\n").contains("declined"));
    assert_eq!(snapshot(home), before);
    for output in [false, true] {
        let result = if output {
            interactive("yes\n")
        } else {
            t.ok(&headless)
        };
        assert!(result.contains("ikarus install --diff"));
        let saved = snapshot(&cfg);
        assert!(saved.values().all(|(m, _)| m & 0o077 == 0));
        assert_eq!(text(cfg.join("host")).trim(), "sample");
        for name in ["hosts.json", "board.json"] {
            assert_eq!(text(cfg.join(name)), text(old.join(name)));
        }
        let config = text(cfg.join("config.toml"));
        for (key, value) in [
            ("cellar", &vault),
            ("cellar_git", &history),
            ("sessions", &sessions),
        ] {
            assert!(config.contains(&format!("{key} = {value:?}")), "{config}");
        }
        t.ok(&headless);
        assert_eq!(snapshot(&cfg), saved);
        fs::remove_dir_all(&cfg).unwrap();
        assert_eq!(snapshot(home), before);
    }
    let file = cfg.join("config.toml");
    put(&file, "[paths]\ncellar=\"/elsewhere\"");
    t.check(&headless, "conflicting paths.cellar");
    assert_eq!(cfg.read_dir().unwrap().count(), 1);
    let original = "# keep\n[features]\ncore=true\n";
    put(&file, original);
    t.ok(&headless);
    assert!(text(file).starts_with(original));
    fs::rename(&cfg, home.join("saved")).unwrap();
    symlink(&sessions, &cfg).unwrap();
    t.check(&headless, "unsafe");
    assert_eq!(sessions.read_dir().unwrap().count(), 0);
}

#[test]
fn configured_remote_board_never_posts_locally() {
    use std::{
        io::{BufRead, BufReader},
        os::unix::net::{UnixListener, UnixStream},
    };
    let t = Setup::new();
    let home = &t.home;
    let legacy = home.join(".config/slopmeister");
    let cfg = home.join(".config/slop");
    let socket = home.join("slopmeister/board/agent.sock");
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    mode(socket.parent().unwrap(), 0o700);
    let listener = UnixListener::bind(&socket).unwrap();
    mode(&socket, 0o600);
    let board = std::thread::spawn(move || {
        let mut calls = vec![];
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            if BufReader::new(&stream).read_line(&mut line).unwrap() == 0 {
                break;
            }
            calls.push(serde_json::from_str::<serde_json::Value>(&line).unwrap()["op"].clone());
            stream.write_all(b"{\"questions\":[]}\n").unwrap();
        }
        calls
    });
    let cli = |action, extra: &[&str], error| {
        let mut cmd = t.cmd(&t.slop);
        cmd.args(["board", action, "--run", "run_abcdef"])
            .args(extra);
        let input = match action {
            "post" => r#"{"title":"Test"}"#,
            _ => "",
        };
        let result = t.run(cmd, input, error);
        if error.is_empty() {
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&result).unwrap(),
                serde_json::json!({"questions":[]})
            );
        }
    };
    let local = r#"{"mode":"local"}"#;
    let remote = r#"{"mode":"remote"}"#;
    let hosts = r#"{"board":{"hosts":{"relay":{}}}}"#;
    let adopt = "ikarus onboard --adopt-existing";
    let override_args = ["--board", "local"];
    put(legacy.join("board.json"), local);
    cli("list", &[], "");
    put(legacy.join("board.json"), remote);
    cli("list", &[], adopt);
    put(legacy.join("host"), "sample");
    put(legacy.join("hosts.json"), hosts);
    cli("post", &[], adopt);
    cli("list", &override_args, "");
    fs::remove_file(legacy.join("board.json")).unwrap();
    cli("list", &[], adopt);
    let file = cfg.join("board.json");
    put(&file, local);
    cli("list", &[], "");
    put(legacy.join("board.json"), local);
    put(&file, remote);
    cli("list", &[], "no remote board configured");
    cli("list", &override_args, "");
    fs::remove_file(&file).unwrap();
    put(cfg.join("hosts.json"), hosts);
    cli("list", &[], "invalid board settings");
    put(cfg.join("host"), "sample");
    cli("list", &[], "board unavailable");
    let endpoint = home.join("unreachable.json");
    put(
        &endpoint,
        serde_json::json!({"agent_socket":home.join("absent.sock")}).to_string(),
    );
    cli(
        "post",
        &["--config", endpoint.to_str().unwrap()],
        "board unreachable",
    );
    put(file, r#"{"mode":"bogus"}"#);
    cli("list", &[], "invalid board settings");
    drop(UnixStream::connect(socket).unwrap());
    assert_eq!(board.join().unwrap(), ["list"; 4]);
}
