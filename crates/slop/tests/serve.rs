use slop_testkit::api::Sandbox;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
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

fn python(home: &Path, case: &str) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = Command::new("python3")
        .current_dir(source)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", home)
        .args(["-B", "-m", "fixtures.serve.client", case])
        .arg(home)
        .arg(SLOP)
        .status()
        .unwrap();
    assert!(status.success(), "Python {case} failed");
}

#[test]
fn python_client() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    python(home, "setup");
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
    python(home, "list");
    python(home, "board");
}

#[test]
fn kernel_peers() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    python(home, "setup");
    python(home, "wrong_uid");
    let mut server = Server(
        sandbox
            .command(SLOP)
            .args(["serve", "board", "--config"])
            .arg(home.join("config/board.json"))
            .spawn()
            .unwrap(),
    );
    for _ in 0..500 {
        if home.join("run/agent.sock").exists() {
            break;
        }
        assert!(server.0.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(10));
    }
    python(home, "denied");
    let mode = home
        .join("run/web.sock")
        .metadata()
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "private web socket");
}

#[test]
fn local_board() {
    for actions in [false, true] {
        let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
        let home = &sandbox.home().canonicalize().unwrap();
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
        let mut server = Server(
            sandbox
                .command(SLOP)
                .args(["serve", "board", "--local", "--config"])
                .arg(path)
                .spawn()
                .unwrap(),
        );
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
        python(home, "local");
        for _ in 0..100 {
            if server.0.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(server.0.try_wait().unwrap().unwrap().success());
    }
}

#[test]
fn grove() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    python(home, "publish");
    let mut server = Server(
        sandbox
            .command(SLOP)
            .args(["serve", "grove", "--config"])
            .arg(home.join("config/grove.json"))
            .arg("--port")
            .arg(std::fs::read_to_string(home.join("port")).unwrap())
            .spawn()
            .unwrap(),
    );
    python(home, "view");
    assert!(server.0.try_wait().unwrap().is_none());
}
