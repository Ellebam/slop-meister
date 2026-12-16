use super::*;

#[test]
fn drive_adopts_only_proven_bytes() {
    let a = Home::new();
    let b = Home::new();
    let docs = tempdir().unwrap();
    for (h, alias) in [(&a, "first"), (&b, "second")] {
        h.config(&format!(
            "[cellar]\nsync='drive'\nalias='{alias}'\n[paths]\ndocuments='{}'\n",
            docs.path().display()
        ));
        h.run(&["init"]);
    }
    for h in [&a, &b] {
        h.note("match", "same");
        h.note("staged", "same");
        h.note("different", "different");
    }
    b.git(&["add", "staged"]);
    a.note("different", "source");
    a.run(&["commit", "Publish", "--", "match", "staged", "different"]);
    let listing = docs.path().join("Backups/vault-head-first.json");
    assert!(listing.is_file());
    b.expect(&["adopt", "--", "match", "staged", "different"], 1);
    assert_eq!(b.git(&["show", "HEAD:match"]), "same");
    assert_eq!(b.git(&["status", "--porcelain"]), "A  staged\n?? different");
    b.expect(&["sync"], 2);
    #[cfg(target_os = "linux")]
    {
        let fake = b.path().join("rclone");
        fs::write(
            &fake,
            r#"#!/bin/sh
set -eu
if [ "$1" = version ]; then echo 'rclone v1.75.0'; exit; fi
echo "$@" >> "$HOME/calls"
case " $* " in
    *' --resync --resync-mode newer '*)
        mkdir -p "$2/_system"
        echo first > "$2/_system/start.md"
        exit 0
        ;;
esac
echo 'cannot find prior Path1 or Path2 listings (private path)' >&2
exit 7
"#,
        )
        .unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        let sync = |home: &Home, args: &[&str], code| {
            let result = home
                .call(args, code)
                .env(
                    "PATH",
                    format!("{}:{}", b.path().display(), std::env::var("PATH").unwrap()),
                )
                .output()
                .unwrap();
            let reason = String::from_utf8_lossy(&result.stderr).into_owned();
            checked(result);
            reason
        };
        let reason = sync(&b, &["drive-sync"], 1);
        assert!(
            reason.contains("--resync") && !reason.contains("private path"),
            "{reason}"
        );
        let first = Home::new();
        first.config("[cellar]\nsync='drive'\n");
        let setup = ["drive-sync", "--resync"];
        sync(&first, &setup, 0);
        first.run(&["init"]);
        assert_eq!(first.git(&["show", "HEAD:_system/start.md"]), "first");
        sync(&first, &setup, 2);
        assert_eq!(
            fs::read_to_string(first.path().join("calls"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        let calls = fs::read_to_string(b.path().join("calls")).unwrap();
        assert!(
            calls.contains("--max-delete 2")
                && calls.contains("--conflict-loser num")
                && !calls.contains("--recover")
                && !calls.contains("cellar.git")
        );
    }
}
