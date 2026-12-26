use super::*;
use slop_core::api::{hex::sha256, state};

/// A stored version, kept where an update keeps it.
fn version(t: &Setup, name: &str, body: &str) -> String {
    let program =
        format!("#!/bin/sh\n[ \"$1\" = --version ] && echo 'slop {name}' && exit\n{body}\n");
    let id = sha256(&program);
    let file = t.home.join(".local/share/slop/releases").join(&id);
    fs::create_dir_all(&file).unwrap();
    write_program(&file.join("slop"), program, 0o755);
    id
}

fn worker(t: &Setup, name: &str, release: &str, planet: &str) -> PathBuf {
    let ws = t.home.join("work").join(name);
    let refs = t.home.join(".local/state/slop/launch-refs");
    put(
        ws.join(".slopmeister-config/state.json"),
        serde_json::json!({"worktree":ws,"release":release,"plot":planet}).to_string(),
    );
    state::save(
        &refs.join(format!("{name}.json")),
        &serde_json::json!({"workspace":ws}),
    )
    .unwrap();
    ws
}

/// The settings repository with one skill in the bot list.
fn settings(t: &mut Setup, skill: &str, planet: Option<&str>) -> String {
    let cwd = std::mem::replace(&mut t.cwd, t.root.join("settings"));
    let slop = t.cwd.join("slop");
    put(
        slop.join("bots.toml"),
        format!(
            "version = 1\nglobal = \"rules.md\"\nshared = \"rules.md\"\n[[bots]]\nname = \"Example\"\nhost = \"sample\"\n\
             role = \"plot\"\nplots = [\"slopmeister\"]\nskills = [\"{skill}\"]\ntool = \"codex\"\nmodel = \"default\"\njob = \"rules.md\"\n"
        ),
    );
    put(slop.join("rules.md"), "Rules");
    let _ = fs::remove_dir_all(slop.join("plots"));
    if let Some(planet) = planet {
        let public = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/plots/slopmeister");
        for entry in public.read_dir().unwrap() {
            let file = entry.unwrap();
            let text = fs::read_to_string(file.path()).unwrap();
            let text = text.replace("slopmeister", planet);
            put(slop.join("plots").join(planet).join(file.file_name()), text);
        }
    }
    t.git(&["init", "-q"]);
    t.git(&["add", "."]);
    t.git(&["commit", "-qm", skill]);
    let commit = t.git(&["rev-parse", "HEAD"]);
    t.cwd = cwd;
    commit
}

#[test]
fn an_overlay_waits_for_each_version_that_a_worker_still_uses() {
    let mut t = Setup::new();
    t.release();
    let home = t.home.clone();
    for dir in [".config/slop", ".local/state/slop/launch-refs"] {
        fs::create_dir_all(home.join(dir)).unwrap();
        mode(home.join(dir), 0o700);
    }
    put(home.join(".config/slop/host"), "sample");
    let more = settings(&mut t, "launch-agent", Some("extra"));
    let known = settings(&mut t, "launch-agent", None);
    let newer = settings(&mut t, "dock", None);
    let repo = t.root.join("settings").to_str().unwrap().to_owned();
    let render = |rev: &str| ["render", "--overlay", &repo, "--revision", rev].map(String::from);
    let run = |args: &[String], error: &str| {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        t.check(&args, error)
    };
    // Someone removed all programs. The worker cannot restart, so it stops nothing.
    worker(&t, "gone", &"7".repeat(64), "slopmeister");
    let reply = run(&render(&more), "");
    assert!(
        reply.contains("the stored version of gone is gone"),
        "{reply}"
    );
    // It must see nothing of the real home, so it says what it was given.
    let old = version(
        &t,
        "1.0.0 (old)",
        &format!(
            r#"[ "$1 $2" = "plots show" ] && [ "$HOME" != '{}' ] && [ -z "$(ls)" ] || exit 9
[ "$(env | grep -c '^XDG_\|^SLOP')" = 0 ] || exit 9
f=$HOME/.config/slop/overlay
grep -qs dock $f/bots.toml && echo "$f/plots: cannot render: $(readlink $f)/bots.toml:9: unknown skill" >&2 && exit 1
[ "$3" = slopmeister ] || [ -d $f/plots/$3 ] && exit
echo "$HOME/.local/share/slop/dist/0a/plots/$3/plot.toml: target: no launchable planet declared" >&2
exit 1"#,
            home.display()
        ),
    );
    // The first versions show only a folder of planets, so they render it with another command.
    let early = version(
        &t,
        "0.7.0 (early)",
        r#"if [ "$*" = "install --diff" ]; then
    [ -f slop ] || exit 9
    f=$HOME/.config/slop/overlay
    grep -q version $f/bots.toml || exit 9
    grep -q dock $f/bots.toml && echo "$(readlink $f)/bots.toml:9: unknown skill" >&2 && exit 1
    mkdir -p "$HOME/.local/share/slop/dist/0a/plots"
    echo 'something else is missing' >&2
    exit 1
fi
[ "$*" = "plots show slopmeister" ] && [ -d "$PLOT_DECLARATIONS" ] || exit 9"#,
    );
    // It lost its restart with settings that went live before. Finished work often keeps its folder.
    let dead = version(
        &t,
        "0.5.0 (dead)",
        r#"f=$HOME/.config/slop/overlay; [ -e $f ] || exit 0
echo "$(readlink $f)/plots/extra/plot.toml: autopilot: unknown key" >&2; exit 1"#,
    );
    for name in ["a", "b", "c", "d"] {
        worker(&t, name, &dead, "slopmeister");
    }
    let mute = version(&t, "0.9.0 (mute)", "exit 3");
    let changed = version(&t, "0.8.0 (changed)", "touch \"$HOME/ran\"; exit 1");
    let mark = t.root.join("ran");
    write_program(
        &home
            .join(".local/share/slop/releases")
            .join(&changed)
            .join("slop"),
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", mark.display()),
        0o755,
    );
    worker(&t, "first", &old, "slopmeister");
    worker(&t, "third", &early, "slopmeister");
    let second = worker(&t, "second", &old, "slopmeister");
    worker(&t, "mute", &mute, "slopmeister");
    worker(&t, "changed", &changed, "slopmeister");
    let broken = worker(&t, "broken", &old, "slopmeister");
    put(broken.join(".slopmeister-config/state.json"), "{");

    let notes = [
        "version 0.5.0 (dead) of 4 workers, among them a, b, c already cannot read the settings, plots/extra/plot.toml: autopilot: unknown key. A restart needs --redispatch --upgrade",
        "version 0.9.0 (mute) of mute cannot answer, so it was not checked, exit code 3 without a reason",
        "the stored version of changed is gone or changed",
        "the stored version of gone is gone or changed",
        "work/broken\" uses, so it was not checked",
    ];
    let told = |reply: &str| {
        for note in notes {
            assert!(reply.contains(note), "{note}: {reply}");
        }
    };
    told(&run(&render(&more), ""));
    told(&t.ok(&["install"]));
    // The planet of a worker must stay. Another worker of the same version does not need it.
    let private = worker(&t, "private", &old, "extra");
    let rollback = ["render", "--rollback"].map(String::from);
    for args in [&render(&known)[..], &rollback] {
        run(
            args,
            "version 1.0.0 (old) of private cannot read this overlay, plots/extra/plot.toml: target: no launchable planet declared\nNothing",
        );
    }
    fs::remove_dir_all(&private).unwrap();
    told(&run(&render(&known), ""));
    // These two have no planet with the live settings already, so one line says why.
    worker(&t, "private", &old, "extra");
    let other = worker(&t, "other", &old, "other");
    let before = snapshot(&home);
    // Only a version that loses its restart is a reason. The others stay notes.
    let out = t.cmd(&t.slop).args(render(&newer)).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let refused = String::from_utf8(out.stderr).unwrap();
    let (reasons, rest) = refused.split_once("Nothing was changed.").unwrap();
    let mut reasons: Vec<_> = reasons.lines().collect();
    reasons.sort_unstable();
    assert_eq!(
        reasons,
        [
            "version 0.7.0 (early) of third cannot read this overlay, bots.toml:9: unknown skill",
            "version 1.0.0 (old) of first, second cannot read this overlay, bots.toml:9: unknown skill",
        ]
    );
    told(rest);
    let planets = "version 1.0.0 (old) of private, other already cannot read the settings, plots/extra/plot.toml: target: no launchable planet declared and plots/other/plot.toml: target: no launchable planet declared. A restart";
    assert!(rest.contains(planets), "{rest}");
    assert_eq!(snapshot(&home), before);

    for ws in [private, other] {
        fs::remove_dir_all(ws).unwrap();
    }

    // The overlay can also be a checkout that moved by itself. Then a restart is lost before the install.
    let overlay = home.join(".config/slop/overlay");
    fs::rename(&overlay, t.root.join("aside")).unwrap();
    symlink(t.root.join("settings/slop"), &overlay).unwrap();
    mode(t.root.join("settings/slop"), 0o700);
    let reply = t.ok(&["install"]);
    told(&reply);
    let lost = "version 1.0.0 (old) of first, second already cannot read the settings, bots.toml:9: unknown skill";
    assert!(reply.contains(lost), "{reply}");

    // A finished worker has no folder any more.
    for name in ["first", "second", "third"] {
        fs::remove_dir_all(second.with_file_name(name)).unwrap();
    }
    let reply = t.ok(&["install"]);
    told(&reply);
    assert!(!reply.contains("first") && !mark.exists(), "{reply}");
}
