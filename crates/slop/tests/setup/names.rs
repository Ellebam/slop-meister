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
    symlink(TARGET, bin.join("ikarus")).unwrap();
    assert_eq!(row(&[&bin, &other, &tools]), "command:ikarus: ok");
    let warning = row(&[&other, &bin, &tools]);
    assert!(
        warning.contains("another program and comes first in PATH"),
        "{warning}"
    );
    assert!(warning.contains("other/ikarus"), "{warning}");
    assert!(row(&[&tools]).contains("add ~/.local/bin to PATH"));
}
