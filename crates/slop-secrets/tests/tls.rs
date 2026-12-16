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
    let mut server = Command::new("python3")
        .arg("-I")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/secrets/https.py"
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
            deadline: Instant::now() + Duration::from_secs(25),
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
        println!(
            "read {i} passed, redirect and echoed credential refused, client={}",
            response["client"]
        );
    }
    server.stdin.take().unwrap().write_all(b"done\n").unwrap();
    assert!(server.wait().unwrap().success());
}
