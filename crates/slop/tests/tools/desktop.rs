use std::{fs, os::unix::fs::PermissionsExt, path::Path};

#[test]
fn desktop_requires_an_explicit_image_and_verified_control() {
    let binary = env!("CARGO_BIN_EXE_slop");
    let sandbox = slop_testkit::api::Sandbox::new(Path::new(binary)).unwrap();
    let root = sandbox.home().canonicalize().unwrap();
    let docker = root.join("docker");
    fs::write(
        &docker,
        r#"#!/bin/sh
set -eu
id=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
state="$HOME/running"
for last do :; done
case "$1" in
context) test "$2" = inspect; echo unix:///fixture ;;
ps) if test -f "$state"; then /bin/cat "$state"; fi ;;
run)
    test "$last" = fixture:local
    case " $* " in *" -p "*) exit 12;; esac
    case " $* " in *" --pull=never "*) ;; *) exit 13;; esac
    case " $* " in *" --cap-drop=ALL "*) ;; *) exit 14;; esac
    echo "$id" > "$state"
    echo "$id" ;;
rm) test "$last" = "$id"; test "$(/bin/cat "$state")" = "$id"; /bin/rm "$state" ;;
exec)
    test "$(/bin/cat "$state")" = "$id"
    case " $* " in *" $id "*) ;; *) exit 15;; esac
    case "$last" in
    *getdisplaygeometry*png:-*) printf '1280 800\n\211PNG\r\n\032\nfixture' ;;
    *getdisplaygeometry*)
        changed=0
        if test -f "$HOME/changed"; then changed=99999; fi
        printf 'client=1\ngeometry=1280 800\nheld=0\ncaps=off\nchanged=%s\n' "$changed" ;;
    *mouseup*) echo 0 ;;
    *mousemove*|*xdotool*"key "*) echo "$last" > "$HOME/input" ;;
    *xclip*) test "$(/bin/cat)" = test ;;
    esac ;;
*) exit 16 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(docker, fs::Permissions::from_mode(0o700)).unwrap();
    let owner = super::confirmed(&root, "owner");
    let other = super::confirmed(&root, "other");
    let check = |ws: &Path, args: &[&str], reason: &str| {
        let out = sandbox
            .command(binary)
            .env("PATH", &root)
            .env("HOME", &root)
            .env("SLOPMEISTER_SESSION_WORKSPACE", ws)
            .arg("desktop")
            .args(args)
            .output()
            .unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.success(), reason.is_empty(), "{args:?} {reply}");
        if !reason.is_empty() {
            assert_eq!(reply["reason"], reason, "{args:?}");
        }
        reply
    };
    let run = |args: &[&str], reason: &str| check(&owner, args, reason);
    let running = root.join("running");
    let start = ["start", "--image", "fixture:local"];
    run(&["start"], "DESKTOP_IMAGE_REQUIRED");
    assert!(!running.exists());
    run(&start, "");
    assert_eq!(run(&["status"], "")["owner"], "owner");
    check(&other, &["shot"], "DESKTOP_OTHER_SESSION");
    let click = ["click", "10", "20"];
    run(&click, "DESKTOP_LOOK_FIRST");
    let shot = run(&["shot"], "");
    let file = Path::new(shot["path"].as_str().unwrap());
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
    let changed = root.join("changed");
    let input = root.join("input");
    let scroll = ["scroll", "12", "4", "-3"];
    fs::write(&changed, "").unwrap();
    run(&scroll, "DESKTOP_SCREEN_CHANGED");
    assert!(!input.exists());
    fs::remove_file(changed).unwrap();
    run(&["shot"], "");
    run(&scroll, "");
    assert!(fs::read_to_string(&input).unwrap().contains("--repeat 3"));
    run(&scroll, "DESKTOP_LOOK_FIRST");
    run(&["shot"], "");
    run(&["click", "10", "20", "--double"], "");
    assert!(fs::read_to_string(&input).unwrap().contains("--repeat 2"));
    run(&["shot"], "");
    run(&["key", "Return"], "DESKTOP_FIELD_REQUIRED");
    run(&["key", "ctrl+a;exit"], "DESKTOP_KEY_REFUSED");
    run(
        &["clip", "https://example.test/"],
        "DESKTOP_URL_ADDRESS_BAR_ONLY",
    );
    run(&["clip", "test"], "");
    run(&["handover"], "");
    run(&["shot"], "DESKTOP_OPERATOR_HAS_CONTROL");
    run(&["takeover"], "");
    run(&click, "DESKTOP_LOOK_FIRST");
    fs::write(&running, "b".repeat(64)).unwrap();
    run(&["stop"], "DESKTOP_CONTAINER_CHANGED");
    fs::write(&running, "a".repeat(64)).unwrap();
    run(&["stop"], "");
    run(&start, "");
    fs::remove_file(&running).unwrap();
    assert_eq!(run(&["status"], "")["result"], "DESKTOP_GONE");
    run(&["stop", "--abandon"], "");
    assert!(!file.exists() && !running.exists());
}
