use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const BINARY: &str = env!("CARGO_BIN_EXE_slop");
const OTHER: &str = "DESKTOP_OTHER_SESSION";
const CONTROL: &str = "DESKTOP_OPERATOR_HAS_CONTROL";
// A file named view stands for a container with a live view and no client yet. The screen starts
// only after the view password file is there.
const DOCKER: &str = r#"#!/bin/sh
set -eu
id=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
state="$HOME/running"
for last do :; done
echo "$*" >> "$HOME/calls"
case "$1" in
images) if test -f "$HOME/image"; then echo "$id"; fi ;;
context) test "$2" = inspect; echo unix:///fixture ;;
ps) if test -f "$state"; then /bin/cat "$state"; fi ;;
run)
    case "$last" in fixture:local) ;; slopmeister-citrix:local) test -f "$HOME/image" ;; *) exit 12 ;; esac
    case " $* " in *" -p "*) test -f "$HOME/view";; esac
    case " $* " in *" --pull=never "*) ;; *) exit 13;; esac
    case " $* " in *" --cap-drop=ALL "*) ;; *) exit 14;; esac
    /bin/rm -f "$HOME/screen" "$HOME/client"
    echo "$id" > "$state"
    echo "$id" ;;
rm) test "$last" = "$id"; test "$(/bin/cat "$state")" = "$id"; /bin/rm "$state" ;;
port) echo 127.0.0.1:6080 ;;
exec)
    test "$(/bin/cat "$state")" = "$id"
    case " $* " in *" $id "*) ;; *) exit 15;; esac
    # With a shm folder the keeper script itself runs, against the commands in fakes.
    case "$last" in *keeper*) if test -d "$HOME/shm"; then
        PATH="$HOME/fakes:/usr/bin:/bin"
        exec /bin/bash -c "$(echo "$last" | sed "s,/dev/shm,$HOME/shm,g")"
    fi ;; esac
    case "$last" in
    *"> /dev/shm/live-view-password"*) /bin/cat > "$HOME/screen" ;;
    *"do xdotool getdisplaygeometry"*) test -f "$HOME/screen" ;;
    *ICAClient/wfica*) /bin/cat > "$HOME/client" ;;
    *mousemove_relative*) echo on > "$HOME/keeper" ;;
    *"rm -f /dev/shm/keeper"*) /bin/rm -f "$HOME/keeper" ;;
    *getdisplaygeometry*png:-*) printf '1280 800\n\211PNG\r\n\032\nfixture' ;;
    *getdisplaygeometry*)
        changed=0
        client=1
        if test -f "$HOME/view" && ! test -f "$HOME/client"; then
            client=0
            if ! test -f "$HOME/Downloads/a.ica"; then (/bin/sleep 1; echo ticket > "$HOME/Downloads/a.ica") >/dev/null 2>&1 & fi
        fi
        if test -f "$HOME/changed"; then changed=99999; fi
        printf 'client=%s\ngeometry=1280 800\nheld=0\ncaps=off\nchanged=%s\n' "$client" "$changed" ;;
    *mouseup*) echo 0 ;;
    *mousemove*|*xdotool*"key "*) echo "$last" > "$HOME/input" ;;
    *xclip*) test "$(/bin/cat)" = test ;;
    esac ;;
*) exit 16 ;;
esac
"#;

fn world() -> (slop_testkit::api::Sandbox, PathBuf) {
    let sandbox = slop_testkit::api::Sandbox::new(Path::new(BINARY)).unwrap();
    let root = sandbox.home().canonicalize().unwrap();
    let docker = root.join("docker");
    slop_testkit::api::write_program(&docker, DOCKER, 0o700);
    (sandbox, root)
}

fn reply(mut command: Command, args: &[&str], reason: &str) -> serde_json::Value {
    let out = command.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    // A terminal can echo an end of input before the reply.
    let json = text.find('{').map_or("", |start| text[start..].trim());
    let reply: serde_json::Value = serde_json::from_str(json).expect(&text);
    assert_eq!(out.status.success(), reason.is_empty(), "{args:?} {reply}");
    if !reason.is_empty() {
        assert_eq!(reply["reason"], reason, "{args:?}");
    }
    if ["DESKTOP_DOCKER_FAILED", "DESKTOP_VIEW_NOT_OPENED"].contains(&reason) {
        let shown = text + &String::from_utf8(out.stderr).unwrap();
        assert!(
            shown.contains(" helper: ended with exit status: 1"),
            "{shown}"
        );
        assert!(!shown.contains("canary"), "{shown}");
    }
    reply
}

fn worker(root: &Path, ws: &Path, args: &[&str], reason: &str) -> serde_json::Value {
    let mut command = Command::new(BINARY);
    command
        .env("PATH", root)
        .env("HOME", root)
        .env("SLOPMEISTER_SESSION_WORKSPACE", ws)
        .arg("desktop")
        .args(args);
    reply(command, args, reason)
}

#[test]
fn desktop_requires_an_explicit_image_and_verified_control() {
    let (_sandbox, root) = world();
    let owner = super::confirmed(&root, "owner");
    let other = super::confirmed(&root, "other");
    let check = |ws: &Path, args: &[&str], reason: &str| worker(&root, ws, args, reason);
    let run = |args: &[&str], reason: &str| check(&owner, args, reason);
    let running = root.join("running");
    let start = ["start", "--image", "fixture:local"];
    run(&["start"], "DESKTOP_IMAGE_REQUIRED");
    assert!(!running.exists());
    run(&start, "");
    assert_eq!(run(&["status"], "")["owner"], "owner");
    check(&other, &["shot"], OTHER);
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
    run(&["clip", "canary"], "DESKTOP_DOCKER_FAILED");
    run(&["handover"], "");
    run(&["shot"], CONTROL);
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

/// Runs without a session, with or without a terminal on standard input.
fn outside(root: &Path, terminal: bool, args: &[&str], reason: &str) -> serde_json::Value {
    reply(without_session(root, terminal, args), args, reason)
}

fn without_session(root: &Path, terminal: bool, args: &[&str]) -> Command {
    let mut command = if terminal {
        let mut command = Command::new("/usr/bin/script");
        if cfg!(target_os = "macos") {
            command
                .args(["-q", "/dev/null", BINARY, "desktop"])
                .args(args);
        } else {
            let line = format!("'{BINARY}' desktop {}", args.join(" "));
            command.args(["-qec", &line, "/dev/null"]);
        }
        command
    } else {
        let mut command = Command::new(BINARY);
        command.stdin(Stdio::null()).arg("desktop").args(args);
        command
    };
    command
        .env("PATH", root)
        .env("HOME", root)
        .env("SHELL", "/bin/sh")
        .env("DESKTOP_VIEW_PASSWORD", "abcdefg1")
        .env_remove("SLOPMEISTER_SESSION_WORKSPACE");
    command
}

#[test]
fn ready_alone_opens_the_view_and_never_shows_its_password() {
    let (_sandbox, root) = world();
    fs::write(root.join("view"), "").unwrap();
    fs::create_dir(root.join("Downloads")).unwrap();
    let ready = |args: &[&str], reason: &str| {
        let mut command = without_session(&root, true, args);
        command.env_remove("DESKTOP_VIEW_PASSWORD");
        reply(command, args, reason)
    };
    let program = |name: &str, script: &str| {
        let text = format!("#!/bin/sh\n{script}\n");
        slop_testkit::api::write_program(&root.join(name), text, 0o700);
    };
    ready(&["ready"], "DESKTOP_IMAGE_REQUIRED");
    fs::write(root.join("image"), "").unwrap();
    let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
    let agent = format!("echo '  41 {chrome} --user-data-dir=/agent'");
    program("ps", &agent);
    let browser = "DESKTOP_NO_BROWSER: open Chrome or set DESKTOP_VIEW_PASSWORD";
    ready(&["ready"], browser);
    assert!(!root.join("running").exists());

    program("ps", &format!("{agent}\necho '  42 {chrome}'"));
    program("osascript", "echo canary; exit 1");
    ready(&["ready"], "DESKTOP_VIEW_NOT_OPENED");
    assert!(!root.join("running").exists());

    program(
        "osascript",
        "echo \"$*\" >> \"$HOME/calls\"\n/bin/cat > \"$HOME/opened\"",
    );
    let result = ready(&["ready"], "");
    let password = fs::read_to_string(root.join("screen")).unwrap();
    assert_eq!(password.len(), 8);
    let link = fs::read_to_string(root.join("opened")).unwrap();
    assert!(link.starts_with("http://127.0.0.1:6080/vnc.html?autoconnect=1&"));
    assert!(link.ends_with(&format!("#password={password}")));
    let calls = fs::read_to_string(root.join("calls")).unwrap();
    assert!(calls.trim_end().lines().any(|line| line.ends_with(" 42")));
    let state = fs::read_to_string(root.join(".local/state/slop/desktop/state.json")).unwrap();
    for text in [&result.to_string(), &calls, &state] {
        assert!(!text.contains(&password));
    }
    outside(&root, true, &["stop"], "");
    ready(&["ready"], "");
    assert_ne!(fs::read_to_string(root.join("screen")).unwrap(), password);
}

#[test]
fn worker_uses_but_never_stops_the_desktop_that_the_operator_started() {
    let (_sandbox, root) = world();
    let owner = super::confirmed(&root, "owner");
    let other = super::confirmed(&root, "other");
    let run = |args: &[&str], reason: &str| worker(&root, &owner, args, reason);
    let (running, keeper) = (root.join("running"), root.join("keeper"));
    let input = root.join("input");
    fs::write(root.join("view"), "").unwrap();
    fs::create_dir(root.join("Downloads")).unwrap();
    let gone = run(&["status"], "");
    assert_eq!(gone["result"], "DESKTOP_GONE");
    assert!(
        gone["next"]
            .as_str()
            .unwrap()
            .contains("ikarus desktop ready")
    );

    let ready = ["ready", "--image", "fixture:local", "--wait", "20"];
    let nobody = "DESKTOP_NO_SESSION_IDENTITY";
    outside(&root, false, &ready, nobody);
    assert!(!running.exists());
    outside(&root, true, &ready, "");
    let desktop = fs::read(&running).unwrap();
    assert!(keeper.exists());

    run(&["shot"], CONTROL);
    run(&["stop"], CONTROL);
    run(&["takeover"], "");
    assert!(!keeper.exists());
    run(&["shot"], "");
    for args in [
        &["shot"][..],
        &["takeover"],
        &["click", "1", "2"],
        &["stop"],
    ] {
        worker(&root, &other, args, OTHER);
    }
    for args in [&["shot"][..], &["takeover"], &["click", "1", "2"]] {
        outside(&root, true, args, nobody);
    }
    outside(&root, false, &["stop"], nobody);
    assert!(!input.exists());
    run(&["click", "1", "2"], "");
    assert!(input.exists());

    run(
        &["stop"],
        "DESKTOP_STARTED_BY_ANOTHER: give it back with ikarus desktop handover",
    );
    run(&["handover"], "");
    assert_eq!(fs::read(&running).unwrap(), desktop);
    assert!(keeper.exists());
    run(&["stop"], CONTROL);
    run(&["takeover"], "");
    outside(&root, true, &["stop"], "");
    assert!(!running.exists());
}

/// The container is always Linux, and so is the flock command that the keeper needs.
#[cfg(target_os = "linux")]
#[test]
fn keeper_moves_one_pixel_and_back_only_while_the_operator_has_control() {
    use std::{thread::sleep, time::Duration};
    let (_sandbox, root) = world();
    let owner = super::confirmed(&root, "owner");
    let run = |args: &[&str]| worker(&root, &owner, args, "");
    for dir in ["shm", "fakes", "Downloads"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    fs::write(root.join("view"), "").unwrap();
    for (name, script) in [
        ("sleep", "test \"$1\" = 240 && exec /bin/sleep 0.1"),
        (
            "pgrep",
            "test \"$*\" = '-x wfica' && test -f \"$HOME/client\"",
        ),
        (
            "xdotool",
            "echo \"$*\" >> \"$HOME/moves\"; /bin/sleep 0.4; echo done >> \"$HOME/moves\"",
        ),
    ] {
        let path = root.join("fakes").join(name);
        slop_testkit::api::write_program(&path, format!("#!/bin/sh\n{script}\n"), 0o700);
    }
    let moves = || fs::read_to_string(root.join("moves")).unwrap_or_default();
    let wait = |ready: &dyn Fn() -> bool| {
        for _ in 0..200 {
            if ready() {
                return;
            }
            sleep(Duration::from_millis(25));
        }
        panic!("no change in the keeper: {}", moves());
    };
    let step = "mousemove_relative -- 1 0 sleep 0.2 mousemove_relative -- -1 0\n";
    let under_way = || moves().ends_with(step);

    outside(
        &root,
        true,
        &["ready", "--image", "fixture:local", "--wait", "20"],
        "",
    );
    wait(&under_way);
    run(&["takeover"]);
    let quiet = moves();
    assert!(
        quiet.ends_with("done\n"),
        "takeover came before the end of a move"
    );
    sleep(Duration::from_secs(1));
    assert_eq!(moves(), quiet);

    run(&["handover"]);
    wait(&|| moves().len() > quiet.len());
    let pid = fs::read_to_string(root.join("shm/keeper")).unwrap();
    let process = Path::new("/proc").join(pid.trim());
    assert!(process.exists());
    fs::remove_file(root.join("client")).unwrap();
    wait(&|| !process.exists());
    assert_eq!(moves().replace(&format!("{step}done\n"), ""), "");
}
