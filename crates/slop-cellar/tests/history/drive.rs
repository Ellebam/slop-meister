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
        slop_testkit::api::write_program(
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
            0o700,
        );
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

#[test]
fn every_command_tells_of_a_note_the_sync_put_aside() {
    let h = Home::new();
    h.run(&["init"]);
    let stderr = |args: &[&str]| {
        let out = h.call(args, 0).output().unwrap();
        let text = String::from_utf8_lossy(&out.stderr).into_owned();
        (checked(out), text)
    };
    let note = "it's $(touch ran).md";
    let copy = "it's $(touch ran).sync-conflict-linux1.md";
    h.commit(note, "# Rows\n\n- base\n- winner\n\n## End\n");
    assert_eq!(stderr(&["status", "--porcelain"]).1, "");

    h.note(copy, "# Rows\n\n- base\n- loser\n\n## End\n");
    h.note("other.md", "text");
    let status = ["status", "--porcelain", "--", note];
    let (stdout, told) = stderr(&status);
    assert!(!stdout.contains("conflict"), "{stdout}");
    assert!(told.starts_with(note) && told.contains(copy), "{told}");
    for args in [
        &["commit", "Other", "--", "other.md"][..],
        &["sweep"],
        &["log"],
    ] {
        assert_eq!(stderr(args).1, told, "{args:?}");
    }

    // One of several, because the walk takes folders in any order.
    let locked = [1, 2, 3, 4, 5, 6, 7, 8].map(|n| h.root().join(format!("locked{n}")));
    let mode = |bits| {
        for dir in &locked {
            fs::create_dir_all(dir).unwrap();
            fs::set_permissions(dir, fs::Permissions::from_mode(bits)).unwrap();
        }
    };
    mode(0);
    let blocked = stderr(&status).1;
    mode(0o700);
    assert_eq!(blocked, told);

    // A changed path in the command could name another file.
    let special = ".kept/a\tb.sync-conflict-drive2.md";
    fs::create_dir(h.root().join(".kept")).unwrap();
    h.note(special, "text");
    let both = stderr(&status).1;
    assert!(both.contains(".kept/a?b.md can lack lines"), "{both}");
    assert_eq!(both.matches("git merge-file").count(), 1, "{both}");
    fs::remove_file(h.root().join(special)).unwrap();

    let merge = &told[told.find("git merge-file").unwrap()..];
    checked(
        h.tool("sh")
            .args(["-c", merge])
            .current_dir(h.path())
            .output()
            .unwrap(),
    );
    assert_eq!(
        fs::read_to_string(h.root().join(note)).unwrap(),
        "# Rows\n\n- base\n- winner\n- loser\n\n## End\n"
    );
    assert!(h.root().join(copy).is_file() && !h.path().join("ran").exists());
    fs::remove_file(h.root().join(copy)).unwrap();
    assert_eq!(stderr(&status).1, "");
}
