use super::*;
use std::process::{Output, Stdio};
use std::time::UNIX_EPOCH;

const HOST: &str = "grove.example.ts.net:8443";
const PAGE: &str = "<!doctype html><title>Test</title>";

fn invoke(cmd: &mut Command, code: i32) -> Output {
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    out
}
fn url(cmd: &mut Command) -> String {
    let url = String::from_utf8(invoke(cmd, 0).stdout)
        .unwrap()
        .trim()
        .to_owned();
    assert!(url.starts_with(&format!("https://{HOST}/")));
    url
}
#[test]
fn publish_cleanup_and_view() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    let pages = home.join("pages");
    fs::create_dir(&pages).unwrap();
    fs::set_permissions(&pages, fs::Permissions::from_mode(0o2750)).unwrap();
    let config = home.join("config/grove.json");
    save(
        &config,
        &json!({"directory":pages,"base_url":format!("https://{HOST}")}),
    )
    .unwrap();
    let alias = home.join("bin/grove");
    symlink(SLOP, &alias).unwrap();
    let input = home.join("input");
    fs::write(&input, PAGE).unwrap();
    let command = |cleanup: bool| {
        let mut cmd = if cleanup {
            sandbox.command(SLOP)
        } else {
            sandbox.command(&alias)
        };
        if cleanup {
            cmd.args(["bloom", "cleanup"]);
        } else {
            cmd.arg("receive");
        }
        cmd.arg("--config")
            .arg(&config)
            .stdin(Stdio::from(fs::File::open(&input).unwrap()));
        cmd
    };
    let receipt = url(&mut command(false));
    let page = pages.join(receipt.rsplit('/').next().unwrap());
    assert_eq!(fs::read_to_string(&page).unwrap(), PAGE);
    assert_eq!(page.metadata().unwrap().mode() & 0o777, 0o640);
    assert_eq!(
        page.metadata().unwrap().gid(),
        pages.metadata().unwrap().gid()
    );
    assert_eq!(
        pages.join(".lock").metadata().unwrap().mode() & 0o777,
        0o600
    );
    fs::File::open(&page)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1))
        .unwrap();
    let unknown = pages.join("unknown");
    fs::write(&unknown, "").unwrap();
    for cleanup in [true, false] {
        let out = invoke(&mut command(cleanup), 65);
        assert!(String::from_utf8_lossy(&out.stderr).contains("GROVE_UNEXPECTED_ENTRY"));
        assert!(page.exists() && unknown.exists());
    }
    fs::remove_file(unknown).unwrap();
    invoke(&mut command(true), 0);
    assert!(!page.exists());
    let large = pages.join(format!("{}.html", "0".repeat(32)));
    let file = fs::File::create(&large).unwrap();
    file.set_len(64 * 1024 * 1024).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(2200000000))
        .unwrap();
    let work = home.join("work");
    invoke(
        sandbox
            .command("/usr/bin/git")
            .args(["init", "-q"])
            .arg(&work),
        0,
    );
    let source = work.join("bloom-test.html");
    fs::write(&source, PAGE).unwrap();
    let publish = |cfg: &Path| {
        let mut cmd = sandbox.command(SLOP);
        cmd.env("HOME", home)
            .env("PATH", "/usr/bin:/bin")
            .args(["bloom", "publish", "--worktree"])
            .arg(&work)
            .arg("--config")
            .arg(cfg)
            .arg("--page")
            .arg(&source);
        cmd
    };
    let refuse = || {
        let out = invoke(&mut publish(&config), 1);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("source"),
            "{out:?}"
        );
    };
    refuse();
    fs::write(work.join(".gitignore"), "bloom-*.html\n").unwrap();
    let link = home.join("other");
    fs::hard_link(&source, &link).unwrap();
    refuse();
    fs::remove_file(link).unwrap();
    let published = url(&mut publish(&config));
    assert!(!large.exists());

    let ssh = home.join(".ssh");
    fs::create_dir(&ssh).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(ssh.join("slopmeister-remote.conf"), "Host test\n").unwrap();
    fs::set_permissions(
        ssh.join("slopmeister-remote.conf"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let remote = home.join("config/remote.json");
    save(
        &remote,
        &json!({"host":"test","base_url":format!("https://{HOST}")}),
    )
    .unwrap();
    let tools = home.join("mock");
    fs::create_dir(&tools).unwrap();
    let stub = tools.join("ssh");
    fs::write(
        &stub,
        r#"#!/bin/sh
case "$*" in *"-- test /bin/zsh -lc '/usr/local/bin/grove receive'") ;; *) exit 2 ;; esac
cat > sent
cat receipt
"#,
    )
    .unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
    symlink("/usr/bin/git", tools.join("git")).unwrap();
    symlink("/bin/cat", tools.join("cat")).unwrap();
    for (receipt, expected) in [
        (published.as_str(), published.as_str()),
        ("https://other.invalid/bad", source.to_str().unwrap()),
    ] {
        fs::write(home.join("receipt"), receipt).unwrap();
        let out = invoke(publish(&remote).env("PATH", &tools), 0);
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);
        assert_eq!(fs::read_to_string(home.join("sent")).unwrap(), PAGE);
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut server = Server(
        sandbox
            .command(SLOP)
            .args(["serve", "grove", "--config"])
            .arg(&config)
            .arg("--port")
            .arg(port.to_string())
            .spawn()
            .unwrap(),
    );
    let request = |method: &str, route: &str, host: &str| {
        let (code, headers, body) =
            http(connect(port), method, route, &format!("Host: {host}"), "");
        assert!(
            headers.contains("sandbox allow-scripts")
                && headers.contains("cache-control: no-store")
        );
        (code, body)
    };
    let path = published.strip_prefix(&format!("https://{HOST}")).unwrap();
    assert_eq!(request("GET", path, HOST), (200, PAGE.to_owned()));
    assert_eq!(request("HEAD", path, HOST), (200, String::new()));
    assert_eq!(request("POST", path, HOST).0, 404);
    assert_eq!(request("GET", path, "other.invalid").0, 404);
    assert_eq!(
        request("GET", path, &format!("{HOST}\r\nOrigin: null")).0,
        404
    );
    for route in [
        "/",
        "/.lock",
        "/../config/grove.json",
        &format!("{path}?query"),
    ] {
        assert_eq!(request("GET", route, HOST).0, 404);
    }
    assert_eq!(request("GET", path, HOST), (200, PAGE.to_owned()));
    assert!(server.0.try_wait().unwrap().is_none());
}
