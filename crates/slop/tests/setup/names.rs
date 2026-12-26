use super::*;

const LINK: &str = ".local/bin/ikarus";
const TARGET: &str = "../share/slop/current/slop";

/// A home with this build as one release and a build from before the second name as the other.
fn releases(current: &str) -> Setup {
    let t = Setup::new();
    let data = Paths::new(&t.home).unwrap().data();
    let this = fs::read(&t.slop).unwrap();
    let old = b"#!/bin/sh\necho 'slop 1.0.0'\n".to_vec();
    for (name, bytes) in [("this", this), ("old", old)] {
        let release = Path::new("releases").join(slop_core::api::hex::sha256(&bytes));
        let bin = data.join(&release).join("slop");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        write_program(&bin, bytes, 0o755);
        let link = if name == current {
            "current"
        } else {
            "previous"
        };
        symlink(release, data.join(link)).unwrap();
    }
    fs::create_dir_all(t.home.join(".local/bin")).unwrap();
    symlink(TARGET, t.home.join(".local/bin/slop")).unwrap();
    t
}

fn version(t: &Setup, name: &str) -> String {
    let mut cmd = t.cmd(t.home.join(".local/bin").join(name));
    cmd.arg("--version");
    t.run(cmd, "", "")
}

#[test]
fn an_update_links_the_second_name_and_the_way_back_takes_it_away() {
    let t = releases("old");
    let link = t.home.join(LINK);
    for _ in 0..2 {
        t.ok(&["update", "--rollback"]);
        assert_eq!(fs::read_link(&link).unwrap(), Path::new(TARGET));
        assert!(version(&t, "ikarus").starts_with("ikarus "));
        assert!(version(&t, "slop").starts_with("slop "));
        // The rules of the older release do not know the second name.
        let report = t.ok(&["update", "--rollback"]);
        assert!(report.contains("unlink .local/bin/ikarus"), "{report}");
        assert!(!link.is_symlink());
        assert_eq!(version(&t, "slop"), "slop 1.0.0\n");
    }
}

#[test]
fn the_way_back_waits_for_another_install() {
    let t = releases("old");
    t.ok(&["update", "--rollback"]);
    let paths = Paths::new(&t.home).unwrap();
    let current = paths.data().join("current");
    let before = fs::read_link(&current).unwrap();
    let lock = paths.state().join("install.lock");
    let other = slop_core::api::lock::Lock::acquire(&lock).unwrap();
    std::thread::scope(|scope| {
        let back = scope.spawn(|| t.ok(&["update", "--rollback"]));
        // Start no program here, because its first start can outlast the 30 seconds of the way back.
        while fs::read_link(&current).unwrap() == before {
            assert!(!back.is_finished());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert!(!back.is_finished() && t.home.join(LINK).is_symlink());
        drop(other);
        let report = back.join().unwrap();
        assert!(report.contains("unlink .local/bin/ikarus"), "{report}");
    });
    assert!(!t.home.join(LINK).is_symlink());
}

/// Session rules have the same check in slop-session. This one walks the rules of the home folder and of the bots.
#[test]
fn every_shipped_rule_has_both_names() {
    let mut t = Setup::new();
    t.cwd = t.root.join("checkout");
    fs::create_dir(&t.cwd).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    copy(&source, &t.cwd);
    t.ok(&["render"]);
    let rule = regex::Regex::new(
        r#"^\s*(?:"(?:Bash\(|command\()?|prefix_rule\(pattern=\[")(?:[^ "]*/)?(slop|ikarus)[ ")]"#,
    )
    .unwrap();
    for file in [
        "assets/home/codex/rules/default.rules",
        "dist/agy/settings.json",
        "dist/claude/settings.json",
        "dist/claude/bots/bot-settings.json.tmpl",
        "dist/claude/bots/lead/settings.json.tmpl",
        "dist/codex/rules/permissions.rules",
        "dist/opencode/permission.json",
    ] {
        let text = text(t.cwd.join(file));
        if file.starts_with("dist/claude/bots/") {
            let settings: serde_json::Value = serde_json::from_str(&text).unwrap();
            let allow = settings["permissions"]["allow"].as_array().unwrap();
            for program in ["ikarus", "slop"] {
                for group in ["mainframe", "cellar"] {
                    let prefix = format!("Bash({program} {group}");
                    let mut grants: Vec<_> = allow
                        .iter()
                        .filter_map(|rule| rule.as_str().unwrap().strip_prefix(&prefix))
                        .collect();
                    grants.sort_unstable();
                    assert_eq!(
                        grants,
                        [" adopt *)", " commit *)", " status *)"],
                        "{file} {prefix}"
                    );
                }
            }
        }
        let mut rules = ["slop", "ikarus"].map(|_| std::collections::BTreeSet::new());
        let mut list = "";
        for line in text.lines() {
            // Allowed under one name and denied under the other is no twin.
            if line.ends_with('[') {
                list = line.trim();
            }
            let Some(name) = rule.captures(line).and_then(|c| c.get(1)) else {
                continue;
            };
            let same = format!("{list}{}NAME{}", &line[..name.start()], &line[name.end()..]);
            rules[usize::from(name.as_str() == "ikarus")]
                .insert(same.trim_end_matches(',').to_owned());
        }
        assert!(!rules[0].is_empty(), "{file}");
        assert_eq!(rules[0], rules[1], "{file}");
    }
}

#[test]
fn mainframe_and_cellar_share_help_and_literal_arguments() {
    let t = Setup::new();
    let help = t.ok(&["mainframe", "--help"]);
    assert!(help.starts_with("mainframe"));
    assert_eq!(t.ok(&["cellar", "--help"]), help);
    let doctor = t.ok(&["doctor", "--help"]);
    assert!(doctor.contains("--mainframe <mainframe>"));
    for text in [t.ok(&["--help"]), help, doctor] {
        assert!(text.contains("mainframe"));
        assert_eq!(text.matches("cellar").count(), 1);
        assert!(text.lines().last().unwrap().contains("cellar"));
    }
    put(t.home.join("notes/CONTEXT.md"), "# Notes");
    for flag in ["--cellar", "--mainframe"] {
        assert!(t.ok(&["doctor", flag, "notes"]).contains("mainframe: ok\n"));
    }
    write_program(
        &t.root.join("clients/obsidian"),
        "#!/bin/sh\necho \"$@\"\n",
        0o700,
    );
    for group in ["cellar", "mainframe"] {
        let args = ["--json", group, "obsidian", "--", "search", "--json"];
        assert_eq!(t.ok(&args), "search --json\n");
        t.check(&[group, "obsidian", "--", "delete"], "not read-only");
    }
}

#[test]
fn another_program_with_the_second_name_stays() {
    let t = releases("old");
    let link = t.home.join(LINK);
    put(&link, "#!/bin/sh\necho scheme\n");
    mode(&link, 0o755);
    for _ in 0..2 {
        t.ok(&["update", "--rollback"]);
        assert_eq!(version(&t, "ikarus"), "scheme\n");
    }
    let report = t.ok(&["update", "--rollback"]);
    assert!(
        report.contains("preserve foreign .local/bin/ikarus"),
        "{report}"
    );
    // Neither an older nor a newer release touches a link that leads to another program.
    let scheme = t.root.join("scheme");
    fs::rename(&link, &scheme).unwrap();
    symlink(&scheme, &link).unwrap();
    for _ in 0..2 {
        t.ok(&["update", "--rollback"]);
        assert_eq!(fs::read_link(&link).unwrap(), scheme);
    }
}

#[test]
fn install_links_the_second_name_and_can_undo_it() {
    let mut t = releases("this");
    t.cwd = t.root.join("stage");
    put(t.cwd.join("dist/claude/CLAUDE.md"), "Global");
    let link = t.home.join(LINK);
    assert!(
        t.ok(&["install", "--diff"])
            .contains("link .local/bin/ikarus")
    );
    assert!(!link.is_symlink());
    t.ok(&["install"]);
    assert!(version(&t, "ikarus").starts_with("ikarus "));
    t.ok(&["install"]);
    t.ok(&["install", "--rollback", LINK]);
    assert!(!link.is_symlink());
}

#[test]
fn doctor_warns_when_another_program_has_the_second_name() {
    let t = releases("this");
    let bin = t.home.join(".local/bin");
    let other = t.root.join("other");
    put(other.join("ikarus"), "#!/bin/sh\n");
    mode(other.join("ikarus"), 0o755);
    let row = |path: &[&Path]| {
        let mut cmd = t.cmd(&t.slop);
        cmd.arg("doctor")
            .env("PATH", std::env::join_paths(path).unwrap());
        let report = t.run(cmd, "", "");
        let row = report
            .lines()
            .find(|line| line.starts_with("command:ikarus:"));
        row.unwrap().to_owned()
    };
    let tools = t.root.join("clients");
    assert!(row(&[&bin, &tools]).contains("run slop install"));
    // Without our own link the folder does not help.
    assert!(row(&[&other, &bin, &tools]).ends_with("first in PATH, use slop"));
    symlink(TARGET, bin.join("ikarus")).unwrap();
    assert_eq!(row(&[&bin, &other, &tools]), "command:ikarus: ok");
    let warning = row(&[&other, &bin, &tools]);
    assert!(
        warning.contains("another program and comes first in PATH"),
        "{warning}"
    );
    assert!(warning.contains("other/ikarus"), "{warning}");
    assert!(warning.contains("put ~/.local/bin before it"), "{warning}");
    assert!(row(&[&tools]).contains("add ~/.local/bin to PATH"));
}

#[test]
fn doctor_reports_two_settings_folders() {
    let t = Setup::new();
    let config = t.home.join(".config");
    let _ = fs::remove_dir_all(config.join("ikarus"));
    fs::create_dir_all(config.join("slop")).unwrap();
    let report = || {
        let mut cmd = t.cmd(&t.slop);
        cmd.arg("doctor");
        t.run(cmd, "", "")
    };
    let row = "settings: problem, both folders exist, ~/.config/ikarus counts and ~/.config/slop is not read";
    assert!(!report().contains("settings: problem"));
    fs::create_dir(config.join("ikarus")).unwrap();
    assert!(report().lines().any(|line| line == row));
}

#[test]
fn a_source_build_makes_the_same_program_under_both_names() {
    let version = |bin: &str| {
        let out = Command::new(bin).arg("--version").output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let [slop, ikarus] = [env!("CARGO_BIN_EXE_slop"), env!("CARGO_BIN_EXE_ikarus")].map(version);
    let rest = |text: &str| text.split_once(' ').unwrap().1.to_owned();
    assert_eq!(rest(&slop), rest(&ikarus));
}
