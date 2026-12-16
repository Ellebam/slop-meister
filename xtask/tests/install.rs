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
    fs::write(&gh, r#"#!/bin/sh
set -eu
[ "$1 $2" = "attestation verify" ]
[ -s "$3" ]
shift 3
[ "$1" = "--bundle" ] && [ -f "$2" ] || exit 1
shift 2
[ "$*" = "--repo Ellebam/slop-meister --signer-workflow Ellebam/slop-meister/.github/workflows/slop.yml --cert-oidc-issuer https://token.actions.githubusercontent.com --source-digest aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa --source-ref refs/pull/42/merge --deny-self-hosted-runners" ]
"#).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o700)).unwrap();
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
    let run = |hash: &str, rev: &str| {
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
            .args([hash, rev, "42"])
            .output()
            .unwrap()
    };
    let good = "a".repeat(40);
    let first = stage(b"first");
    assert!(run(&first, &good).status.success());
    assert!(run(&first, &good).status.success());
    for path in [root.join("releases"), root.join("current")] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    let second = stage(b"second");
    for (out, reason) in [
        (run(&first, &good), "digest mismatch"),
        (run(&second, &"b".repeat(40)), "attestation refused"),
    ] {
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(reason));
        assert_eq!(fs::read(root.join("current/slop")).unwrap(), b"first");
        assert!(!root.join("previous").is_symlink());
        assert_eq!(fs::read_dir(root.join("releases")).unwrap().count(), 1);
    }
    assert!(run(&second, &good).status.success());
    assert_eq!(fs::read(root.join("current/slop")).unwrap(), b"second");
    assert_eq!(fs::read(root.join("previous/slop")).unwrap(), b"first");
}
