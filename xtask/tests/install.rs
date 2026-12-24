use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn verify_before_switching() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("install");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let gh = dir.path().join("gh");
    let calls = dir.path().join("gh-calls");
    let write_cert = |signer: &str, id: &str, expected_ref: &str| {
        slop_testkit::api::write_program(
            &gh,
            format!(
                r#"#!/bin/sh
set -eu
echo called >> "{calls}"
[ "$1 $2" = "attestation verify" ]
[ -s "$3" ]
shift 3
[ "$1" = "--bundle" ] && [ -f "$2" ] || exit 1
shift 2
[ "$*" = "--repo {signer} --signer-workflow {signer}/.github/workflows/slop.yml --cert-oidc-issuer https://token.actions.githubusercontent.com --source-digest aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa --source-ref {expected_ref} --deny-self-hosted-runners --format json --jq .[].verificationResult.signature.certificate.sourceRepositoryIdentifier" ]
echo {id}
"#,
                calls = calls.display()
            ),
            0o700,
        );
    };
    let write_gh = |expected_ref: &str| {
        write_cert("Ellebam/slop-meister", "1413165074", expected_ref);
    };
    write_gh("refs/pull/42/merge");
    let target = if cfg!(target_os = "macos") {
        "aarch64-apple-darwin"
    } else {
        "x86_64-unknown-linux-musl"
    };
    let name = format!("slop-{target}");
    let stage = |data: &[u8]| {
        let hash: String = Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        fs::write(dir.path().join(&name), data).unwrap();
        fs::write(dir.path().join("SHA256SUMS"), format!("{hash}  {name}\n")).unwrap();
        fs::write(dir.path().join("bundle.json"), "{}").unwrap();
        hash
    };
    let run = |hash: &str, rev: &str, target_ref: &str| {
        Command::new("/bin/sh")
            .args([
                "-c",
                r#"umask 0002 && exec "$@""#,
                "sh",
                env!("CARGO_BIN_EXE_xtask"),
            ])
            .env_clear()
            .env("PATH", dir.path())
            .arg("install")
            .arg(dir.path())
            .arg(&root)
            .args([hash, rev, target_ref])
            .output()
            .unwrap()
    };
    let good = "a".repeat(40);
    let first = stage(b"first");
    // Near-miss ref arguments must fail before invoking gh.
    for bad_ref in ["0", "Main", "refs/heads/main", " main", "+5", ""] {
        let out = run(&first, &good, bad_ref);
        assert!(!out.status.success(), "must refuse {bad_ref:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("invalid digest, revision or ref"),
            "unexpected error for {bad_ref:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(!calls.exists(), "invalid ref args must not invoke gh");

    assert!(run(&first, &good, "42").status.success());
    assert!(run(&first, &good, "42").status.success());
    for path in [root.join("releases"), root.join("current")] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    let second = stage(b"second");
    for (out, reason) in [
        (run(&first, &good, "42"), "digest mismatch"),
        (run(&second, &"b".repeat(40), "42"), "attestation refused"),
        (run(&second, &good, "main"), "attestation refused"),
    ] {
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(reason));
        assert_eq!(fs::read(root.join("current/slop")).unwrap(), b"first");
        assert!(!root.join("previous").is_symlink());
        assert_eq!(fs::read_dir(root.join("releases")).unwrap().count(), 1);
    }

    // Main-branch ref installs matching commit and refuses wrong commit or PR ref.
    write_gh("refs/heads/main");
    for (out, reason) in [
        (run(&second, &"b".repeat(40), "main"), "attestation refused"),
        (run(&second, &good, "42"), "attestation refused"),
    ] {
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(reason));
        assert_eq!(fs::read(root.join("current/slop")).unwrap(), b"first");
        assert!(!root.join("previous").is_symlink());
    }
    assert!(run(&second, &good, "main").status.success());
    assert_eq!(fs::read(root.join("current/slop")).unwrap(), b"second");
    assert_eq!(fs::read(root.join("previous/slop")).unwrap(), b"first");

    // After a rename the name differs and the repository ID stays.
    let third = stage(b"third");
    for (signer, id) in [
        ("Ellebam/slopmeister", "1"),
        ("Ellebam/ikarus", "1"),
        ("stranger/ikarus", "1413165074"),
        ("Ellebam/other", "1413165074"),
    ] {
        write_cert(signer, id, "refs/heads/main");
        let out = run(&third, &good, "main");
        assert!(!out.status.success(), "must refuse {signer} {id}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("attestation refused"));
        assert_eq!(fs::read(root.join("current/slop")).unwrap(), b"second");
    }
    for (signer, body) in [
        ("Ellebam/slopmeister", "third"),
        ("Ellebam/ikarus", "fourth"),
        ("Ellebam/slop-meister", "fifth"),
    ] {
        let hash = stage(body.as_bytes());
        write_cert(signer, "1413165074", "refs/heads/main");
        assert!(
            run(&hash, &good, "main").status.success(),
            "must accept {signer}"
        );
        assert_eq!(
            fs::read(root.join("current/slop")).unwrap(),
            body.as_bytes()
        );
    }
}
