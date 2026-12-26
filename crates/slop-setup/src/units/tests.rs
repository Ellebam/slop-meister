use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

fn executable(file: &Path) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    slop_testkit::api::write_program(file, "#!/bin/sh\necho \"$1\"\n", 0o700);
}

#[test]
fn primary_calendar_and_runtime_pause() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap().join("a & b");
    for (name, day, date) in [
        ("weekly", 1, "Mon *-*-* 08:00:00"),
        ("glean", 0, "Sun *-*-* 20:30:00"),
    ] {
        let unit = WORKSTATION
            .iter()
            .find(|u| u.args == ["node", "schedule", name])
            .unwrap();
        let linux = systemd(unit);
        assert!(linux[1].1.contains(date));
        assert!(linux[0].1.contains(&format!("node schedule {name}")));
        let xml = plist(unit, home.to_str().unwrap());
        assert!(xml.contains(&format!("<key>Weekday</key><integer>{day}</integer>")));
        assert!(xml.contains("a &amp; b/.local/bin"));
        let time = if day == 1 { (8, 0) } else { (20, 30) };
        assert!(xml.contains(&format!(
            "<key>Hour</key><integer>{}</integer><key>Minute</key><integer>{}</integer>",
            time.0, time.1
        )));
        assert!(xml.contains(&format!("<string>schedule</string><string>{name}</string>")));
        let run = || schedule::prepare(&home, name).unwrap();
        assert!(run().is_none());
        let cfg = home.join(".config/slopmeister");
        std::fs::create_dir_all(&cfg).unwrap();
        let file = cfg.join(format!("{name}.json"));
        std::fs::write(
            &file,
            r#"{"plot":"example","repository":"~/","checkout":"~/"}"#,
        )
        .unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(schedule::prepare(&home, name).is_err());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let command = run().unwrap();
        assert_eq!(command.get_current_dir().unwrap(), home);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args[0], "launch");
        assert_eq!(args[1], home);
        assert!(
            args[3]
                .to_str()
                .unwrap()
                .starts_with(&format!("example-{name}-"))
        );
        if name == "weekly" {
            assert_eq!(args[4..], ["--weekly-update", "--tool", "claude"]);
        } else {
            assert_eq!(args.len(), 4);
        }
        for folder in [cfg, home.join(".config/slop")] {
            std::fs::create_dir_all(&folder).unwrap();
            let marker = folder.join(format!("{name}-paused"));
            std::fs::write(&marker, "").unwrap();
            assert!(run().is_none());
            std::fs::remove_file(&marker).unwrap();
            symlink("missing", &marker).unwrap();
            assert!(run().is_none());
            std::fs::remove_file(marker).unwrap();
            assert!(run().is_some());
        }
        for bad in [
            r#"{"plot":"-bad","repository":"~/","checkout":"~/"}"#,
            r#"{"plot":"valid","checkout":"~/","repository":"relative"}"#,
            r#"{"plot":"valid","repository":"~/","checkout":"~/","extra":1}"#,
            &" ".repeat(8193),
        ] {
            std::fs::write(&file, bad).unwrap();
            assert!(schedule::prepare(&home, name).is_err());
        }
        std::fs::remove_file(&file).unwrap();
        symlink("missing", &file).unwrap();
        assert!(schedule::prepare(&home, name).is_err());
        assert!(schedule::prepare(&home, "../job").is_err());
    }
}

const CELLAR: Unit = Unit {
    name: "slop-cellar",
    args: &["cellar", "sweep", "--kind", "scheduled"],
    part: hosts::Part::AgentHosts,
    feature: "core",
    account: Account::Agent,
    schedule: Schedule::Daily(&[8, 20]),
};

#[test]
fn mac_cellar_is_verify_only() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let base = home.join("Library/LaunchAgents");
    std::fs::create_dir_all(&base).unwrap();
    let file = base.join("local.vault-commit.plist");
    let text = plist(&CELLAR, home.to_str().unwrap());
    assert!(text.contains("VaultCommit.app") && !text.contains("slop-cellar"));
    std::fs::write(&file, &text).unwrap();
    let helper = home.join(".vault-git/bin/vault-commit.sh");
    let app = home.join(".vault-git/VaultCommit.app/Contents/MacOS/applet");
    let check = || {
        inspect::plan(&home, &[&CELLAR], true, true, true)
            .err()
            .unwrap()
            .to_string()
    };
    let missing = check();
    assert!(missing.contains("applet") && missing.contains("vault-commit.sh"));
    for subdir in [
        ".vault-git",
        ".vault-git/bin",
        ".vault-git/VaultCommit.app",
        ".vault-git/VaultCommit.app/Contents",
        ".vault-git/VaultCommit.app/Contents/MacOS",
    ] {
        let dir = home.join(subdir);
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    executable(&app);
    executable(&helper);
    let script = include_str!("../../../../assets/plots/vault/bin/vault-commit.sh");
    std::fs::write(&helper, script.replace("cellar", "mainframe")).unwrap();
    assert!(check().contains("drifted helper"));
    std::fs::write(&helper, script).unwrap();
    assert!(inspect::plan(&home, &[&CELLAR], true, true, true).is_ok());
    let jobs = inspect::plan(&home, &[&CELLAR], true, false, false).unwrap();
    apply(&home, &jobs, true, |_, args| match args {
        ["print", label] if label.ends_with("/slop-cellar") => Ok(113),
        ["print", label] if label.ends_with("/local.vault-commit") => Ok(0),
        _ => panic!("unexpected applet change {args:?}"),
    })
    .unwrap();
    assert!(!base.join("slop-cellar.plist").exists());
    std::fs::remove_file(&app).unwrap();
    symlink(&helper, &app).unwrap();
    assert!(check().contains("applet"));
    std::fs::write(&helper, format!("echo unsafe\n{script}")).unwrap();
    assert!(check().contains("vault-commit.sh"));
    std::fs::write(&helper, script).unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(check().contains("vault-commit.sh"));
    std::fs::write(base.join("slop-cellar.plist"), "old").unwrap();
    std::fs::write(&file, "wrong").unwrap();
    let errors = check();
    assert!(errors.contains("duplicate") && errors.contains("drift"));
    assert!(inspect::plan(&home, &[&CELLAR], true, false, true).is_err());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "wrong");
    assert_eq!(std::fs::read_to_string(helper).unwrap(), script);
}

#[test]
fn launchd_log_paths() {
    for unit in WORKSTATION {
        let xml = plist(unit, "/Users/a & <b>");
        for (key, suffix) in [("StandardOutPath", "out"), ("StandardErrorPath", "err")] {
            let expected = format!(
                "<key>{key}</key><string>/Users/a &amp; &lt;b&gt;/Library/Logs/{}.{suffix}</string>",
                unit.name
            );
            assert!(xml.contains(&expected), "{expected}");
        }
    }
}

#[test]
fn apply_only_changes_affected_jobs() {
    for mac in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap().join("a & <b>");
        let units = WORKSTATION.iter().collect::<Vec<_>>();
        let plan = || inspect::plan(&home, &units, mac, false, false).unwrap();
        let err = apply(&home, &plan(), mac, |_, _| Ok(0)).unwrap_err();
        assert!(err.to_string().contains("duplicate loaded schedule"));
        assert!(!home.join("Library").exists() && !home.join(".config").exists());
        let mut starts = 0;
        apply(&home, &plan(), mac, |_, args| match args {
            ["print", _] => Ok(113),
            ["--user", "is-active", "slopmeister-host-meter.timer"] => Ok(4),
            ["bootstrap", ..] | ["--user", "restart", _] => {
                starts += 1;
                Ok(0)
            }
            ["--user", "daemon-reload"] | ["--user", "enable", _] => Ok(0),
            _ => panic!("{args:?}"),
        })
        .unwrap();
        assert_eq!(starts, 3);
        inspect::plan(&home, &units, mac, true, false).unwrap();
        apply(&home, &plan(), mac, |_, args| match args {
            ["print", label] if label.contains("/local.") => Ok(113),
            ["--user", "is-active", "slopmeister-host-meter.timer"] => Ok(4),
            ["print", _] | ["--user", "is-enabled" | "is-active", _] => Ok(0),
            _ => panic!("unexpected mutation {args:?}"),
        })
        .unwrap();
        let stale = inspect::plan(&home, &[units[0], units[0]], mac, true, true)
            .err()
            .unwrap()
            .to_string();
        assert!(
            stale.contains("duplicate unit declaration")
                && stale.contains("slop-weekly")
                && stale.contains("slop-glean")
        );
        if mac {
            for unit in &units {
                let path = home.join(format!("Library/LaunchAgents/{}.plist", unit.name));
                let xml = std::fs::read_to_string(&path).unwrap();
                assert_eq!(xml, plist(unit, home.to_str().unwrap()));
                std::fs::write(&path, xml.replace(".err</string>", ".out</string>")).unwrap();
                let error = inspect::plan(&home, &units, true, true, false)
                    .err()
                    .unwrap();
                assert!(
                    error
                        .to_string()
                        .contains(&format!("{}.plist: unit drift", unit.name))
                );
                std::fs::write(path, xml).unwrap();
            }
        } else {
            std::fs::write(
                home.join(".config/systemd/user/slop-meter.service"),
                "changed",
            )
            .unwrap();
            let jobs = plan();
            assert_eq!(jobs[0].changes.len(), 1);
            let mut restarted = vec![];
            apply(&home, &jobs, false, |_, args| match args {
                ["--user", "is-active", "slopmeister-host-meter.timer"] => Ok(4),
                ["--user", "restart", name] => {
                    restarted.push(name.to_string());
                    Ok(0)
                }
                _ => Ok(0),
            })
            .unwrap();
            assert_eq!(restarted, ["slop-meter.timer"]);
        }
    }
}

#[test]
fn failed_activation_keeps_changes_visible_for_retry() {
    for mac in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let units = [&WORKSTATION[0]];
        let plan = || inspect::plan(&home, &units, mac, false, false).unwrap();
        let first = &plan()[0].changes[0].path;
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::write(first, "old schedule").unwrap();
        let err = apply(&home, &plan(), mac, |_, args| match args {
            ["print", label] if label.ends_with("/local.host-meter") => Ok(113),
            ["--user", "is-active", "slopmeister-host-meter.timer"] => Ok(4),
            ["print", _] => Ok(0),
            ["bootout", _] | ["--user", "daemon-reload"] => Ok(1),
            _ => panic!("{args:?}"),
        })
        .unwrap_err();
        assert!(err.to_string().contains("service control failed"));
        assert_eq!(std::fs::read_to_string(first).unwrap(), "old schedule");
        assert!(inspect::plan(&home, &units, mac, true, false).is_err());
        let retry = plan();
        assert_eq!(retry[0].changes.len(), if mac { 1 } else { 2 });
        let mut loaded = false;
        apply(&home, &retry, mac, |_, args| match args {
            ["print", _] => Ok(113),
            ["--user", "is-active", "slopmeister-host-meter.timer"] => Ok(4),
            ["bootstrap", ..] | ["--user", "restart", _] => {
                loaded = true;
                Ok(0)
            }
            ["--user", "daemon-reload"] | ["--user", "enable", _] => Ok(0),
            _ => panic!("{args:?}"),
        })
        .unwrap();
        assert!(loaded);
        inspect::plan(&home, &units, mac, true, false).unwrap();
    }
}
