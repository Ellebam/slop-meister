use super::*;
#[path = "actions.rs"]
mod actions;
#[path = "improve.rs"]
mod improve;
const LOGIN: &str = "Tailscale-User-Login: operator@example.invalid";
const VIEWER: &str = "https://viewer.invalid";
const HOST: &str = "board.invalid";
const MAC: &str = "X-Forwarded-For: 192.0.2.1";

pub(super) fn setup(home: &Path, user: u32) {
    let uid = user.to_string();
    save(&home.join("config/board.json"),&json!({
        "store":home.join("state/board.sqlite"),"agent_socket":home.join("run/agent.sock"),
        "web_socket":home.join("run/web.sock"),"agent_user":uid,"web_user":uid,
        "operator_device_id":"test-mac","operator_phone_device_id":"test-phone",
        "tailscale_socket":home.join("run/whois.sock"),"operator":"operator@example.invalid",
        "origin":"https://board.invalid","ikarus_origins":"https://viewer.invalid null","orca":home.join("bin/orca")
    })).unwrap();
}

struct Board<'a> {
    home: &'a Path,
    port: Option<u16>,
}
impl Board<'_> {
    fn call(&self, op: &str, mut req: Value) -> Value {
        let dir = if self.port.is_some() {
            "state/slopmeister/board"
        } else {
            "run"
        };
        let mut sock = UnixStream::connect(self.home.join(dir).join("agent.sock")).unwrap();
        sock.set_read_timeout(Some(HANG)).unwrap();
        req["op"] = op.into();
        req["run"] = "run_abcdef".into();
        if self.port.is_none() && req.get("environment").is_none() {
            req["environment"] = "test".into();
        }
        writeln!(sock, "{req}").unwrap();
        let mut line = String::new();
        BufReader::new(sock).read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn deny(&self, op: &str, req: Value) {
        let response = self.call(op, req);
        let err = response["error"].as_str().unwrap_or_default();
        assert!(
            ["refused", "no question", "full"]
                .iter()
                .any(|e| err.contains(e)),
            "{op}: {response}"
        );
    }
    fn post(&self, q: Value) -> u64 {
        let response = self.call("post", json!({"question":q}));
        response["number"]
            .as_u64()
            .unwrap_or_else(|| panic!("{response}"))
    }
    fn remote(
        &self,
        path: &str,
        form: &str,
        host: &str,
        origin: &str,
        extra: &str,
    ) -> (u16, String) {
        let socket = UnixStream::connect(self.home.join("run/web.sock")).unwrap();
        socket.set_read_timeout(Some(HANG)).unwrap();
        let mut headers = format!("Host: {host}\r\nOrigin: {origin}");
        if !extra.is_empty() {
            headers.push_str("\r\n");
            headers.push_str(extra);
        }
        let (code, _, body) = http(
            socket,
            if form.is_empty() { "GET" } else { "POST" },
            path,
            &headers,
            form,
        );
        (code, body)
    }
    fn web(&self, path: &str, form: &str, status: u16) -> Value {
        let (code, body) = if let Some(port) = self.port {
            let host = format!("127.0.0.1:{port}");
            let (code, _, body) = http(
                connect(port),
                if form.is_empty() { "GET" } else { "POST" },
                path,
                &format!("Host: {host}\r\nOrigin: http://{host}"),
                form,
            );
            (code, body)
        } else {
            self.remote(path, form, HOST, VIEWER, LOGIN)
        };
        assert_eq!(code, status, "{path}: {body}");
        serde_json::from_str(&body).unwrap()
    }
    fn page(&self) -> Value {
        self.web("/api/questions", "", 200)
    }
    fn token(&self) -> String {
        self.page()["questions"][0]["token"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

#[test]
fn remote_board() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    setup(home, home.metadata().unwrap().uid());
    let _server = remote(&sandbox, home);
    let b = Board { home, port: None };
    assert_eq!(b.post(json!({"title":"Synthetic question"})), 1);
    assert_eq!(
        b.call(
            "post",
            json!({"environment":"other","question":{"title":"Other question"}})
        )["number"],
        2
    );
    let list = b.call("list", json!({}));
    assert_eq!(list["questions"].as_array().unwrap().len(), 1);
    assert_eq!(list["questions"][0]["title"], "Synthetic question");
    for (host, origin, extra, status) in [
        (HOST, VIEWER, "", 403),
        (
            HOST,
            VIEWER,
            "Tailscale-User-Login: operator@example.invalid\r\nTailscale-Funnel-Request: 1",
            403,
        ),
        (HOST, "null", LOGIN, 403),
        ("localhost", VIEWER, LOGIN, 200),
        ("other.invalid", VIEWER, LOGIN, 403),
    ] {
        assert_eq!(
            b.remote("/api/questions", "", host, origin, extra).0,
            status
        );
    }
    identity(&b);
    slider(&b);
    screenshot(&b);
    documents(&b);
    capacity(&b);
}

fn identity(b: &Board) {
    let listener = std::os::unix::net::UnixListener::bind(b.home.join("run/whois.sock")).unwrap();
    let peer = std::thread::spawn(move || {
        for (addr, device) in [
            (1, "test-mac"),
            (2, "test-phone"),
            (2, "test-phone"),
            (3, "other"),
            (3, "other"),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            while !line.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            }
            assert!(line.contains(&format!("?addr=192.0.2.{addr} ")));
            write!(
                stream,
                "HTTP/1.0 200 OK\r\n\r\n{}",
                json!({"Node":{"StableID":device,"Addresses":[format!("192.0.2.{addr}/32")]}})
            )
            .unwrap();
        }
    });
    for (addr, login, device) in [
        (1, false, "mac"),
        (2, false, ""),
        (2, true, "phone"),
        (3, false, ""),
        (3, true, "none"),
    ] {
        let extra = format!(
            "X-Forwarded-For: 192.0.2.{addr}{}",
            if login {
                format!("\r\n{LOGIN}")
            } else {
                String::new()
            }
        );
        let (code, body) = b.remote("/api/questions", "", HOST, VIEWER, &extra);
        if device.is_empty() {
            assert_eq!(code, 403);
        } else {
            assert_eq!(code, 200);
            assert_eq!(
                serde_json::from_str::<Value>(&body).unwrap()["device"],
                device
            );
        }
    }
    peer.join().unwrap();
}

fn slider(b: &Board) {
    let q = json!({"title":"Choose 🎨","input":{"type":"number","min":1,"max":8}});
    let n = b.post(q.clone());
    assert_eq!(b.post(q), n);
    assert_eq!(b.page()["device"], "none");
    let path = format!("/api/answer/{n}");
    let form = format!("token={}&use=yes", b.token());
    b.web(&path, "token=wrong&value=7&use=yes", 400);
    b.web(&path, &format!("{form}&value=9"), 400);
    for (value, outcome) in [(7, "stored"), (6, "taken")] {
        assert_eq!(
            b.web(&path, &format!("{form}&value={value}"), 200)["outcome"],
            outcome
        );
    }
    assert_eq!(b.call("pending", json!({}))["pending"][0]["number"], n);
    notice(b);
    b.deny("withdraw", json!({"number":n}));
    b.deny("take", json!({"number":2}));
    assert_eq!(
        b.call("take", json!({"number":n}))["answer"],
        json!({"type":"number","value":7,"note":""})
    );
    b.deny("take", json!({"number":n}));
}

fn notice(b: &Board) {
    let root = b.home;
    let entry = root.join("bin/decision-board");
    symlink(SLOP, &entry).unwrap();
    let config = root.join("config/board.json");
    let input = root.join("input");
    fs::write(&input, "{\"op\":\"pending\"}\n").unwrap();
    let out = Command::new(entry)
        .env_clear()
        .args(["request", "--config"])
        .arg(&config)
        .stdin(fs::File::open(input).unwrap())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["pending"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let orca = root.join("bin/orca");
    slop_testkit::api::write_program(
        &orca,
        r#"#!/bin/sh
case "$2" in
run-show) echo '{"ok":true,"result":{"run":{"id":"run_abcdef","legacy":0,
"coordinator_handle":"term_test"}}}' ;;
send) echo "$@" > notice
      if test -f allow; then
          echo '{"ok":true,"result":{"messageId":"msg_example"}}'; else echo '{}'; fi ;;
*) exit 1 ;;
esac
"#,
        0o700,
    );
    for accepted in [false, true] {
        if accepted {
            fs::write(root.join("allow"), "").unwrap();
        }
        let out = Command::new(SLOP)
            .current_dir(root)
            .env_clear()
            .args(["serve", "board-notify", "--config"])
            .arg(&config)
            .arg("--once")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(i32::from(!accepted)), "{out:?}");
        let msg = fs::read_to_string(root.join("notice")).unwrap();
        assert!(msg.contains("--on test --to term_test") && !msg.contains("Choose"));
        assert_eq!(
            b.call("pending", json!({}))["pending"]
                .as_array()
                .unwrap()
                .is_empty(),
            accepted
        );
    }
}
fn screenshot(b: &Board) {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let n = b.post(json!({"title":"Screenshot","images":[png]}));
    let path = format!("/api/image/{n}/1");
    assert_eq!(b.web(&path, "", 200)["data"], png);
    assert_eq!(b.call("read", json!({"number":n}))["state"], "open");
    assert_eq!(b.call("remove", json!({"number":n})), json!({"removed":n}));
    b.web(&path, "", 404);
}

fn documents(b: &Board) {
    let group = r#"<radio-group name="answer"><radio value="1">Blue</radio><radio value="2">Green</radio></radio-group>"#;
    let marker = "#!opendil/v1\n";
    let before = b.call("list", json!({}));
    let question =
        |context: String| json!({"title":"Choose","options":["Blue","Green"],"context":context});
    for context in [
        format!("#!opendil/v2\n{group}"),
        format!("{marker}{}", &group[..group.len() - 1]),
        format!("{marker}{}", group.replace("\"2\"", "\"3\"")),
        format!("{marker}{}", group.replace("answer", "other")),
        format!("{marker}{group}<AsyncImage query=\"Map\" attachment=\"1\"/>"),
        format!("{marker}{group}<box>{{state}}</box>"),
    ] {
        b.deny("post", json!({"question":question(context)}));
    }
    assert_eq!(b.call("list", json!({})), before);
    let q = question(format!("{marker}{group}"));
    let n = b.post(q.clone());
    assert_eq!(b.post(q.clone()), n);
    let shown = &b.page()["questions"][0];
    assert_eq!(shown["number"], n);
    assert_eq!(shown["context"], q["context"]);
    let path = format!("/api/answer/{n}");
    let form = format!("token={}", b.token());
    b.web(&path, &format!("{form}&choice=3"), 400);
    b.web(&path, &format!("{form}&choice=2&source=phone"), 400);
    assert_eq!(
        b.web(&path, &format!("{form}&choice=2"), 200)["outcome"],
        "stored"
    );
    let answer = &b.call("take", json!({"number":n}))["answer"];
    assert_eq!(answer["choice"], 2);
    assert_eq!(answer["option"], "Green");
    b.deny("take", json!({"number":n}));
}

fn capacity(b: &Board) {
    for q in [
        json!({"title":"Bad","images":["aW52YWxpZA=="]}),
        json!({"title":"Too large","context":"a".repeat(17000)}),
        json!({"title":"Extra","unexpected":true}),
    ] {
        b.deny("post", json!({"question":q}));
    }
    let mut q = json!({"title":"Limit","context":"🎨".repeat(4000),"recommendation":""});
    let bytes = json!({"op":"post","run":"run_abcdef","environment":"test","question":q})
        .to_string()
        .len();
    // Two objects with seven keys, five commas and a final newline.
    let remaining = 16384 - bytes - 13;
    q["recommendation"] = "a".repeat(remaining + 1).into();
    b.deny("post", json!({"question":q}));
    q["recommendation"] = "a".repeat(remaining).into();
    let n = b.post(q);
    assert_eq!(b.call("remove", json!({"number":n}))["removed"], n);
    let n = b.post(json!({"title":"Dismiss"}));
    b.web(
        &format!("/api/remove/{n}"),
        &format!("token={}", b.token()),
        400,
    );
    assert_eq!(b.call("withdraw", json!({"number":n}))["removed"], n);
    for i in 0..48 {
        b.post(json!({"title":format!("Test {i}")}));
    }
    b.deny("post", json!({"question":{"title":"Full"}}));
    assert_eq!(b.post(json!({"title":"Synthetic question"})), 1);
    let page = b.page();
    let token = page["questions"].as_array().unwrap().last().unwrap()["token"]
        .as_str()
        .unwrap();
    assert_eq!(
        b.web("/api/answer/1", &format!("token={token}&note=OK"), 200)["outcome"],
        "stored"
    );
    assert!(b.post(json!({"title":"Full"})) > 50);
}

pub(super) fn local(home: &Path, port: u16, actions: bool) {
    let dir = home.join("state/slopmeister/board");
    assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o700);
    assert_eq!(
        dir.join("agent.sock").metadata().unwrap().mode() & 0o777,
        0o600
    );
    let b = Board {
        home,
        port: Some(port),
    };
    assert_eq!(
        b.call("status", json!({}))["url"],
        format!("http://127.0.0.1:{port}/")
    );
    b.deny("pending", json!({}));
    assert!(
        http(
            connect(port),
            "GET",
            "/",
            &format!("Host: 127.0.0.1:{port}"),
            ""
        )
        .2
        .contains("Decision board")
    );
    // Only a board that has the display names sends them.
    let planets = json!({"garden":"Ikarus"});
    assert_eq!(b.page().get("planets"), actions.then_some(&planets));
    actions::check(&b, actions);
    assert_eq!(b.call("stop", json!({}))["stopped"], true);
}

/// Names the device behind an address, as the private network does.
fn devices(home: &Path) {
    let listener = std::os::unix::net::UnixListener::bind(home.join("run/whois.sock")).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            while !line.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            }
            let last = if line.contains("192.0.2.1 ") { 1 } else { 3 };
            let device = if last == 1 { "test-mac" } else { "other" };
            let node =
                json!({"Node":{"StableID":device,"Addresses":[format!("192.0.2.{last}/32")]}});
            write!(stream, "HTTP/1.0 200 OK\r\n\r\n{node}").unwrap();
        }
    });
}

#[test]
fn a_review_press_counts_once_for_its_exact_target() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    setup(home, home.metadata().unwrap().uid());
    let _server = remote(&sandbox, home);
    let b = Board { home, port: None };
    let review = |task: &str, stage: &str, used: u64| json!({"kind":"review","target":{"task":task,"stage":stage,"used":used}});
    let question = |a: &Value| json!({"title":"One more review?","actions":[a]});
    let shown = review("demo", "end", 2);
    for bad in [
        review("", "end", 2),
        review("demo\n", "end", 2),
        review("demo", "security", 2),
        review("demo", "end", 0),
        json!({"kind":"review","target":{"task":"demo","stage":"end"}}),
        json!({"kind":"review","text":"More","target":shown["target"]}),
    ] {
        b.deny("post", json!({"question":question(&bad)}));
    }
    let merge = json!({"kind":"merge","target":{"forge":"github","repository":"github.com/example/demo","pull_request":7,"branch":"main","head":"a".repeat(40),"base":"b".repeat(40)}});
    for mixed in [[&shown, &merge], [&merge, &shown]] {
        b.deny(
            "post",
            json!({"question":{"title":"Both?","actions":mixed}}),
        );
    }
    devices(home);
    let mac = MAC;
    for (fresh, counts) in [
        (shown.clone(), true),
        (review("other", "end", 2), false),
        (review("demo", "plan", 2), false),
        (review("demo", "end", 3), false),
    ] {
        let n = b.post(question(&shown));
        let path = format!("/api/answer/{n}");
        let form = format!("action=1&token={}", b.token());
        // Nobody but the operator, from a device the board knows, on the page it knows.
        let stranger = "X-Forwarded-For: 192.0.2.3";
        for (origin, extra, why) in [
            (VIEWER, "", "no login"),
            (VIEWER, stranger, "another device"),
            ("https://other.invalid", mac, "another page"),
        ] {
            assert_eq!(b.remote(&path, &form, HOST, origin, extra).0, 403, "{why}");
        }
        let unknown = format!("{stranger}\r\n{LOGIN}");
        assert_eq!(b.remote(&path, &form, HOST, VIEWER, &unknown).0, 400);
        for outcome in ["stored", "taken"] {
            let (code, body) = b.remote(&path, &form, HOST, VIEWER, mac);
            assert_eq!(code, 200, "{body}");
            assert!(body.contains(outcome), "{body}");
        }
        let answer = &b.call("take", json!({"number":n,"expect":fresh}))["answer"];
        assert_eq!(answer["matched"].is_object(), counts, "{fresh}: {answer}");
        b.deny("take", json!({"number":n,"expect":fresh}));
        assert!(b.remote(&path, &form, HOST, VIEWER, mac).1.contains("gone"));
    }
    // The board gives the operator's answer to nobody after the worker took the question back.
    let n = b.post(question(&shown));
    let form = format!("action=1&token={}", b.token());
    b.call("withdraw", json!({"number":n}));
    let late = b.remote(&format!("/api/answer/{n}"), &form, HOST, VIEWER, mac);
    assert!(late.1.contains("gone"), "{late:?}");
}
