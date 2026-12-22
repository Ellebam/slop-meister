#[path = "../src/action/transport/mod.rs"]
mod transport;

use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use transport::Client;

#[test]
fn system_curl_reads_both_routes() {
    println!("{}", transport::backend().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let prepared = std::env::var_os("SLOP_TEST_TLS_DIR");
    let root = prepared
        .as_deref()
        .map_or(dir.path(), std::path::Path::new)
        .canonicalize()
        .unwrap();
    let mut server = Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/secrets/https.mjs"
        ))
        .args(prepared.is_some().then_some("--serve"))
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(server.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let ports: Vec<u16> = line
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    assert_eq!(ports.len(), 2);
    let anchor = root.join("ca.crt");
    let bundle = std::fs::read(root.join("client.p12")).unwrap();
    for (i, port) in ports.into_iter().enumerate() {
        let origin = format!("https://127.0.0.1:{port}");
        let mut client = Client {
            origin: &origin,
            token: "inert-test",
            ca: Some(&anchor),
            certificate: (i == 1).then_some((bundle.as_slice(), "test-only")),
            deadline: Instant::now() + Duration::from_secs(90),
            requests: 0,
        };
        if cfg!(target_os = "macos") && prepared.is_some() && i == 0 {
            // Check the default curl trust store before introducing a client identity.
            client.ca = None;
            let control = client
                .send("GET", "rest/api/2/myself", None)
                .expect("guest curl must trust the fixture without a pin or client certificate");
            assert_eq!(control["name"], "test-user");
            assert_eq!(control["client"], false);
            println!("default trust passed without a client certificate");
            client.ca = Some(&anchor);
        }
        if cfg!(target_os = "macos") && i == 1 {
            assert_eq!(
                client.send("GET", "rest/api/2/myself", None),
                Err("CONFIG_INVALID")
            );
            if prepared.is_none() {
                println!(
                    "client with CA pin refused. Unpinned read needs SLOP_TEST_TLS_DIR in a trusted guest"
                );
                continue;
            }
            client.ca = None;
        }
        let response = client.send("GET", "rest/api/2/myself", None).unwrap();
        assert_eq!(response["name"], "test-user");
        assert_eq!(response["client"], i == 1);
        assert_eq!(
            client.send("GET", "redirect", None),
            Err("HTTP_STATUS_REFUSED")
        );
        assert_eq!(client.send("GET", "echo", None), Err("RESPONSE_INVALID"));
        if i == 0 {
            images(&mut client, &origin);
        }
        println!(
            "read {i} passed, redirect and echoed credential refused, client={}",
            response["client"]
        );
    }
    server.stdin.take().unwrap().write_all(b"done\n").unwrap();
    assert!(server.wait().unwrap().success());
}

fn images(client: &mut Client, origin: &str) {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0";
    let before = client.requests;
    let mut get = |path: &str, limit| client.image(&format!("{origin}/image/{path}"), limit);
    // The server refuses a request with credentials, so this also proves that none were sent.
    assert_eq!(
        get("ok?signature=private", PNG.len()),
        (PNG.into(), Ok(200))
    );
    let (_, short) = get("ok?signature=private", PNG.len() - 1);
    assert_eq!(short, Err("RESPONSE_TOO_LARGE"));
    assert_eq!(get("moved", 4096), (vec![], Ok(302)));
    assert_eq!(get("declared", 4096).1, Err("RESPONSE_TOO_LARGE"));
    // Without a declared length the bytes are counted while they arrive.
    let (bytes, endless) = get("endless", 100_000);
    assert_eq!(endless, Err("RESPONSE_TOO_LARGE"));
    assert!(bytes.len() > 100_000 && bytes.len() <= 100_004);
    // The end of the read is reserved for its result, and the request count is shared.
    let deadline = client.deadline;
    client.deadline = Instant::now() + Duration::from_secs(59);
    let url = format!("{origin}/image/ok?signature=private");
    assert_eq!(client.image(&url, 4096), (vec![], Err("ACTION_TIMEOUT")));
    client.deadline = Instant::now() + Duration::from_millis(60_500);
    let url_slow = format!("{origin}/image/slow");
    assert_eq!(client.image(&url_slow, 4096).1, Err("ACTION_TIMEOUT"));
    client.deadline = deadline;
    assert_eq!(client.requests, before + 6);
    let used = std::mem::replace(&mut client.requests, 100);
    assert_eq!(client.image(&url, 4096), (vec![], Err("SEARCH_LIMIT")));
    client.requests = used;
}
