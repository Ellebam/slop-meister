use slop_testkit::api::Sandbox;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

const SLOP: &str = env!("CARGO_BIN_EXE_slop");

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        self.0.wait().unwrap();
    }
}

fn remote(sandbox: &Sandbox, home: &Path) -> Server {
    let mut server = Server(
        sandbox
            .command(SLOP)
            .args(["serve", "board", "--config"])
            .arg(home.join("config/board.json"))
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    while !home.join("run/agent.sock").exists() {
        assert_eq!(
            server.0.try_wait().unwrap(),
            None,
            "Board exited before accepting agent requests"
        );
        assert!(start.elapsed() < Duration::from_secs(10), "no agent socket");
        std::thread::sleep(Duration::from_millis(10));
    }
    server
}

#[test]
fn fresh_board() {
    for (origins, pointer) in [
        ("", "Answer questions in Ikarus."),
        (
            "https://viewer.invalid https://ikarus.invalid",
            "Answer questions in Ikarus: https://ikarus.invalid/",
        ),
    ] {
        let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
        let home = &sandbox.home().canonicalize().unwrap();
        let db = home.join("state/board.sqlite");
        let uid = home.metadata().unwrap().uid().to_string();
        let web = home.join("run/web.sock");
        let config = serde_json::json!({
            "store":db, "agent_socket":home.join("run/agent.sock"), "web_socket":web,
            "agent_user":uid, "web_user":uid, "operator":"operator@example.invalid",
            "origin":"https://board.invalid", "ikarus_origins":origins,
        });
        let path = home.join("config/board.json");
        std::fs::write(&path, config.to_string()).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let _server = remote(&sandbox, home);
        assert_eq!(db.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let mut stream = UnixStream::connect(web).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nTailscale-User-Login: operator@example.invalid\r\n\r\n").unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 200"));
        assert!(
            reply.contains("content-security-policy: default-src 'none'; frame-ancestors 'none'")
        );
        assert!(reply.ends_with(&format!("\r\n\r\n{pointer}\n")));
    }
}

#[path = "serve/board.rs"]
mod board;
#[test]
fn kernel_peers() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    board::setup(home, home.metadata().unwrap().uid() + 1);
    let _server = remote(&sandbox, home);
    for name in ["web.sock", "agent.sock"] {
        let mut peer = UnixStream::connect(home.join("run").join(name)).unwrap();
        // macOS refuses the limit once the server has closed. The read then returns at once.
        if let Err(error) = peer.set_read_timeout(Some(Duration::from_secs(2))) {
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        }
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }
    let mode = home
        .join("run/web.sock")
        .metadata()
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "private web socket");
}

fn local_config(home: &Path, actions: bool) -> u16 {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let path = home.join("local.json");
    std::fs::write(
        &path,
        serde_json::json!({"actions":actions,"port":port}).to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    port
}

#[test]
fn linked_state() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    let link = home.join("linked");
    local_config(home, false);
    std::os::unix::fs::symlink(home.join("state"), &link).unwrap();
    let mut server = Server(
        sandbox
            .command(SLOP)
            .env("XDG_STATE_HOME", link)
            .args(["serve", "board", "--local", "--config"])
            .arg(home.join("local.json"))
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    while server.0.try_wait().unwrap().is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "linked state accepted"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!server.0.wait().unwrap().success());
    let mut error = String::new();
    server
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut error)
        .unwrap();
    assert!(error.contains("without symbolic links"));
    assert!(!home.join("state/slopmeister/board/board.sqlite3").exists());
}

#[test]
fn local_board() {
    for actions in [false, true] {
        let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
        let home = &sandbox.home().canonicalize().unwrap();
        let port = local_config(home, actions);
        let mut command = sandbox.command(SLOP);
        command
            .env("HOME", home)
            .env("XDG_STATE_HOME", home.join("state"))
            .args(["serve", "board", "--local"]);
        if actions {
            command.arg("--config").arg(home.join("local.json"));
        } else {
            let config = home.join(".config/slop");
            std::fs::create_dir_all(&config).unwrap();
            std::fs::copy(home.join("local.json"), config.join("board.json")).unwrap();
        }
        let mut server = Server(command.spawn().unwrap());
        for _ in 0..500 {
            if home.join("state/slopmeister/board/agent.sock").exists() {
                break;
            }
            assert!(server.0.try_wait().unwrap().is_none(), "local board exited");
            std::thread::sleep(Duration::from_millis(10));
        }
        if !actions {
            let idle: Vec<_> = (0..16)
                .map(|_| std::net::TcpStream::connect(("127.0.0.1", port)).unwrap())
                .collect();
            // Give the listener time to fill all web slots before the agent calls.
            std::thread::sleep(Duration::from_millis(100));
            let mut agent =
                UnixStream::connect(home.join("state/slopmeister/board/agent.sock")).unwrap();
            agent
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            writeln!(agent, "{}", serde_json::json!({"op":"status"})).unwrap();
            let mut line = String::new();
            BufReader::new(agent)
                .read_line(&mut line)
                .expect("agent stalled behind idle web clients");
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&line).unwrap()["board"],
                "local"
            );
            drop(idle);
        }
        board::local(home, port, actions);
        for _ in 0..100 {
            if server.0.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(server.0.try_wait().unwrap().unwrap().success());
    }
}

use serde_json::{Value, json};
use slop_core::state::save;
use std::fs;
use std::net::TcpStream;
use std::os::unix::fs::symlink;
#[path = "serve/grove.rs"]
mod grove;

fn http(
    mut stream: impl Read + Write,
    method: &str,
    path: &str,
    headers: &str,
    form: &str,
) -> (u16, String, String) {
    write!(stream,"{method} {path} HTTP/1.1\r\n{headers}\r\nConnection: close\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",form.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let (head, body) = reply.split_once("\r\n\r\n").unwrap();
    (
        head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        head.to_lowercase(),
        body.to_owned(),
    )
}
fn connect(port: u16) -> TcpStream {
    let start = Instant::now();
    loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => {
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                return stream;
            }
            Err(e)
                if start.elapsed() < Duration::from_secs(3)
                    && e.kind() == std::io::ErrorKind::ConnectionRefused =>
            {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(e) => panic!("{e}"),
        }
    }
}
