use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Output},
};
use tempfile::{TempDir, tempdir};

struct Home(TempDir);
fn checked(out: Output) -> String {
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}

// Run the real command handler with a private environment even under parallel cargo test.
#[test]
fn command() {
    let Some(raw) = std::env::var_os("CELLAR_TEST_ARGS") else {
        return;
    };
    let args: Vec<String> = serde_json::from_str(raw.to_str().unwrap()).unwrap();
    let args = args.into_iter().map(Into::into).collect::<Vec<_>>();
    let expected = std::env::var("CELLAR_EXPECTED")
        .unwrap()
        .parse::<u8>()
        .unwrap();
    assert_eq!(slop_cellar::api::run(&args), Some(ExitCode::from(expected)));
}

impl Home {
    fn new() -> Self {
        Self(tempdir().unwrap())
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
    fn root(&self) -> PathBuf {
        self.path().join(".slop/cellar")
    }
    fn dir(&self) -> PathBuf {
        self.path().join(".local/share/slop/cellar.git")
    }
    fn tool(&self, prog: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut c = Command::new(prog);
        c.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.path())
            .env("GIT_CONFIG_NOSYSTEM", "1");
        for who in ["AUTHOR", "COMMITTER"] {
            for (key, value) in [
                ("NAME", "Test"),
                ("EMAIL", "test@example.invalid"),
                ("DATE", "2025-01-02T03:04:05Z"),
            ] {
                c.env(format!("GIT_{who}_{key}"), value);
            }
        }
        c
    }
    fn call(&self, args: &[&str], code: u8) -> Command {
        let mut c = self.tool(std::env::current_exe().unwrap());
        c.args(["--exact", "command", "--nocapture"])
            .env(
                "CELLAR_TEST_ARGS",
                serde_json::to_string(&[&["cellar"][..], args].concat()).unwrap(),
            )
            .env("CELLAR_EXPECTED", code.to_string());
        c
    }
    fn expect(&self, args: &[&str], code: u8) -> String {
        checked(self.call(args, code).output().unwrap())
    }
    fn run(&self, args: &[&str]) -> String {
        self.expect(args, 0)
    }
    fn git(&self, args: &[&str]) -> String {
        checked(
            self.tool("git")
                .current_dir(self.root())
                .arg("--git-dir")
                .arg(self.dir())
                .arg("--work-tree")
                .arg(self.root())
                .args(args)
                .output()
                .unwrap(),
        )
    }
    fn note(&self, name: &str, s: &str) {
        fs::write(self.root().join(name), s).unwrap()
    }
    fn commit(&self, name: &str, s: &str) {
        self.note(name, s);
        self.run(&["commit", "Save note", "--", name]);
    }
    fn config(&self, text: &str) {
        let dir = self.path().join(".config/slop");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), text).unwrap();
        fs::set_permissions(dir.join("config.toml"), fs::Permissions::from_mode(0o600)).unwrap()
    }
}
#[test]
fn history_preserves_literal_names_and_unrelated_index_entries() {
    let a = Home::new();
    fs::create_dir_all(a.root().join("_system")).unwrap();
    fs::create_dir_all(a.root().join(".obsidian/plugins")).unwrap();
    a.note("_system/start.md", "hello");
    a.note(".obsidian/plugins/example", "untrusted");
    a.note(".obsidian/workspace.json", "volatile");
    a.note(".DS_Store", "ignore");
    a.run(&["init"]);
    assert_eq!(
        a.git(&["ls-tree", "-r", "--name-only", "HEAD"]),
        "_system/start.md"
    );
    assert_eq!(a.git(&["show", "HEAD:_system/start.md"]), "hello");
    a.note("other", "index");
    a.git(&["add", "other"]);
    a.note("other", "local");
    a.note("*.md", "exact");
    a.note("unrelated.md", "ignore");
    a.expect(&["commit", "Save note", "*.md"], 2);
    a.expect(&["commit", "Bad", "--", "../file"], 2);
    a.expect(&["commit", "Bad", "--", "_system"], 2);
    let args = ["commit", "Save note", "--", "*.md"];
    a.run(&args);
    assert_eq!(a.git(&["show", "HEAD:*.md"]), "exact");
    assert_eq!(a.git(&["log", "-1", "--format=%s"]), "Save note");
    assert_eq!(a.git(&["show", ":other"]), "index");
    assert_eq!(
        a.git(&["status", "--porcelain"]),
        "AM other\n?? unrelated.md"
    );
}

#[test]
fn log_takes_a_note_and_shows_a_deleted_one_too() {
    let a = Home::new();
    a.run(&["init"]);
    a.commit("one.md", "one");
    a.note("two.md", "two");
    a.run(&["commit", "Other", "--", "two.md"]);
    fs::remove_file(a.root().join("one.md")).unwrap();
    a.run(&["commit", "Remove", "--", "one.md"]);
    for args in [&["log", "one.md"][..], &["log", "--", "one.md"]] {
        let rows = a.run(args);
        assert!(
            rows.contains(" Remove") && rows.contains(" Save note") && !rows.contains(" Other"),
            "{rows}"
        );
    }
    a.expect(&["log", "--", "never.md"], 1);
    for refused in [
        "../one.md",
        "/one.md",
        "_system",
        "-5",
        "--format=%an",
        "-p",
    ] {
        a.expect(&["log", refused], 2);
    }
    a.expect(&["log", "one.md", "-p"], 2);
    a.expect(&["log", "--"], 2);
}

#[test]
fn shared_repository_requires_safe_permissions_before_commit() {
    let b = Home::new();
    b.run(&["init"]);
    let mode = |value| fs::set_permissions(b.dir(), fs::Permissions::from_mode(value)).unwrap();
    mode(0o775);
    b.note("next", "shared");
    let save = ["commit", "Rust save", "--", "next"];
    let result = b.call(&save, 1).output().unwrap();
    assert!(String::from_utf8_lossy(&result.stderr).contains("chmod go-w"));
    checked(result);
    mode(0o755);
    b.run(&save);
    assert_eq!(b.git(&["show", "HEAD:next"]), "shared");
}
#[test]
fn shared_lease_and_recovery() {
    let a = Home::new();
    a.run(&["init"]);
    a.commit("test.md", "original");
    let path = a.dir().join("slopmeister-coordination/commit.lock");
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let guard = slop_cellar::api::acquire(&a.dir()).unwrap();
    a.expect(&["sweep"], 75);
    a.note("test.md", "new");
    checked(
        a.call(&["commit", "test", "--", "test.md"], 75)
            .env("SLOPMEISTER_VAULT_LOCKED", "1")
            .output()
            .unwrap(),
    );
    assert!(a.run(&["sweep", "--kind", "scheduled"]).contains("busy"));
    assert_eq!(a.git(&["show", "HEAD:test.md"]), "original");
    drop(guard);
    a.run(&["sweep"]);
    let bundle = a.dir().parent().unwrap().join("vault-history.bundle");
    let b = Home::new();
    b.run(&["init", "--from-bundle", bundle.to_str().unwrap()]);
    assert_eq!(a.git(&["rev-parse", "HEAD"]), b.git(&["rev-parse", "HEAD"]));
    assert_eq!(fs::read(b.root().join("test.md")).unwrap(), b"new");
    assert_eq!(b.git(&["remote"]), "");
    let wrong = a.call(&["commit", "Mix folders", "--", "foreign"], 1);
    b.note("foreign", "other");
    checked({
        let mut c = wrong;
        c.env("SLOP_CELLAR", b.root()).output().unwrap()
    });
    assert_eq!(a.git(&["status", "--porcelain"]), "");
    fs::remove_file(a.root().join("test.md")).unwrap();
    a.note("other", "staged");
    a.git(&["add", "other"]);
    assert!(a.run(&["sweep"]).contains("deletion"));
    assert_eq!(a.git(&["show", ":other"]), "staged");
    assert_eq!(a.git(&["show", "HEAD:test.md"]), "new");
}
#[test]
fn sync_two_hosts() {
    let a = Home::new();
    let b = Home::new();
    let remote = tempdir().unwrap();
    checked(
        a.tool("git")
            .args(["init", "--bare", "-b", "main"])
            .arg(remote.path())
            .output()
            .unwrap(),
    );
    a.run(&["init"]);
    a.run(&["sweep"]);
    b.run(&[
        "init",
        "--from-bundle",
        a.dir()
            .parent()
            .unwrap()
            .join("vault-history.bundle")
            .to_str()
            .unwrap(),
    ]);
    for h in [&a, &b] {
        h.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    }
    a.commit("one", "1");
    a.run(&["sync"]);
    b.run(&["sync"]);
    assert_eq!(b.git(&["show", "HEAD:one"]), "1");
    a.commit("two", "2");
    b.commit("three", "3");
    a.run(&["sync"]);
    b.note("staged", "index");
    b.git(&["add", "staged"]);
    b.note("staged", "edited");
    b.run(&["sync"]);
    a.run(&["sync"]);
    assert_eq!(a.git(&["rev-parse", "HEAD"]), b.git(&["rev-parse", "HEAD"]));
    assert_eq!(b.git(&["show", ":staged"]), "index");
    assert_eq!(fs::read(b.root().join("staged")).unwrap(), b"edited");
    assert_eq!(a.git(&["show", "HEAD:three"]), "3");
    a.commit("one", "left");
    b.commit("one", "right");
    a.run(&["sync"]);
    let old = b.git(&["rev-parse", "HEAD"]);
    b.expect(&["sync"], 1);
    assert_eq!(b.git(&["rev-parse", "HEAD"]), old);
    assert_eq!(fs::read(b.root().join("one")).unwrap(), b"right");
}

mod drive;

#[test]
fn notes_and_read_only_tools() {
    let a = Home::new();
    a.run(&["init"]);
    a.note("other.md", "# Sample topic\n");
    a.note("index.md", "[[other#Sample topic]]\n");
    a.run(&["lint"]);
    a.note("index.md", "[[other#Absent]]\n");
    a.expect(&["lint"], 1);
    a.expect(&["lint", "--area", "../other"], 2);
    // Verify fast-path link resolution preserves exact filesystem and sorted-order semantics.
    fs::create_dir_all(a.root().join("sub")).unwrap();
    a.note(
        "sub/child.md",
        "[ok](../other#sample-topic)\n[[OTHER#Sample topic]]\n",
    );
    a.note("index.md", "[[other#Sample topic]]\n");
    a.run(&["lint"]);
    for broken in [
        "[x](missing/../other.md)\n",
        "[x](other.md/)\n",
        "[x](other.md/.)\n",
        "[x](./other.md) [x](./other.md/)\n",
        "[x](other.md/../other.md)\n",
        "[[../../etc/passwd]]\n",
    ] {
        a.note("index.md", broken);
        a.expect(&["lint"], 1);
    }
    std::os::unix::fs::symlink(a.root().join("other.md"), a.root().join("alias.md")).unwrap();
    a.note("index.md", "[x](alias.md) [x](alias.md/)\n");
    a.expect(&["lint"], 1);
    fs::remove_file(a.root().join("alias.md")).unwrap();
    // A trailing slash must stay unresolved even if a hidden `.md` file exists inside that folder.
    fs::create_dir_all(a.root().join("section")).unwrap();
    a.note("section/.md", "# Hidden\n");
    a.note("index.md", "[x](section/)\n");
    a.expect(&["lint"], 1);
    fs::remove_dir_all(a.root().join("section")).unwrap();
    // A symlink target can use a file as a folder too.
    std::os::unix::fs::symlink("other.md/", a.root().join("slash.md")).unwrap();
    a.note("index.md", "[[other#Sample topic]]\n");
    a.run(&["lint"]);
    a.note("index.md", "[x](slash.md)\n");
    a.expect(&["lint"], 1);
    fs::remove_file(a.root().join("slash.md")).unwrap();
    fs::create_dir_all(a.root().join("nest/deep")).unwrap();
    std::os::unix::fs::symlink(a.root().join("nest/deep"), a.root().join("ln")).unwrap();
    a.note("b.md", "# Root B\n");
    a.note("index.md", "[x](ln/../b.md)\n");
    a.expect(&["lint"], 1);
    fs::remove_file(a.root().join("ln")).unwrap();
    fs::create_dir_all(a.root().join("a")).unwrap();
    fs::create_dir_all(a.root().join("z")).unwrap();
    a.note("a/foo.md", "# Real\n");
    a.note("z/foo", "plain\n");
    a.note("index.md", "[[foo#Absent]]\n");
    a.expect(&["lint"], 1);
    a.note("index.md", "[[other#Sample topic]]\n");
    a.run(&["lint"]);
    std::os::unix::fs::symlink(a.root().join("other.md"), a.root().join("copy.md")).unwrap();
    a.note("copy (1).md", "# Dup\n");
    a.expect(&["lint"], 1);
    fs::remove_file(a.root().join("copy (1).md")).unwrap();
    fs::remove_file(a.root().join("copy.md")).unwrap();
    fs::create_dir(a.root().join("To-Do")).unwrap();
    let tasks = "## Active\n- [ ] pending 📅 2020-01-01\n- [x] complete\n  detail\n## Done\n";
    a.note("To-Do/demo.md", tasks);
    a.run(&["todos", "--today", "2026-01-02"]);
    let read = || fs::read_to_string(a.root().join("To-Do/demo.md")).unwrap();
    assert_eq!(read(), tasks);
    a.run(&[
        "todos",
        "--today",
        "2026-01-02",
        "--apply",
        "--add",
        "demo: new",
    ]);
    assert!(read().contains("pending 📅 2026-01-02\n## Done\n- [x] complete\n  detail"));
    fs::create_dir_all(a.root().join("fields/demo/check")).unwrap();
    a.note("fields/_INDEX.md", "## Engagements\n| Sample | sample |\n");
    a.note("fields/demo/check/set.md","| id | field | kind | question | expect | reject | sources |\n|1|demo|one|Where?|here||other.md#Sample topic|\n");
    a.run(&["questions", "check", "--set", "fields/demo/check/set.md"]);
    a.expect(&["obsidian", "--", "delete"], 2);
    let fake = a.path().join("obsidian");
    slop_testkit::api::write_program(&fake, "#!/bin/sh\necho \"$@\"\n", 0o700);
    assert!(
        checked(
            a.call(&["obsidian", "--", "search", "--json"], 0)
                .env("PATH", a.path())
                .output()
                .unwrap()
        )
        .contains("search --json")
    );
}

#[test]
fn keep_older_history_after_rebuild() {
    let a = Home::new();
    let b = Home::new();
    a.run(&["init"]);
    a.commit("old", "irreplaceable");
    a.run(&["sweep"]);
    b.run(&["init"]);
    let bundle = |h: &Home| h.dir().parent().unwrap().join("vault-history.bundle");
    let original = fs::read(bundle(&a)).unwrap();
    let dest = bundle(&b);
    fs::write(&dest, &original).unwrap();
    fs::File::open(&dest)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    let out = b.call(&["sweep"], 1).output().unwrap();
    assert_eq!(fs::read(dest).unwrap(), original);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("older history kept"),
        "{out:?}"
    );
    checked(out);
}

#[test]
fn named_writes_reject_git_metadata_before_staging() {
    let h = Home::new();
    h.run(&["init"]);
    let old = h.git(&["rev-parse", "HEAD"]);
    h.config("[cellar]\nsync='drive'\nalias='test'\n");
    for path in [".gitmodules", "_system/.GitModules", "_system/.git/info"] {
        h.expect(&["adopt", "--", path], 2);
        if !path.ends_with("/info") {
            h.note(path, "metadata");
        }
        h.expect(&["commit", "Reject", "--", path], 2);
    }
    assert_eq!(h.git(&["rev-parse", "HEAD"]), old);
    assert!(h.git(&["diff", "--cached", "--name-only"]).is_empty());
}

#[test]
fn adopt_without_drive_names_the_setting_and_changes_nothing() {
    for config in ["", "[cellar]\nsync='none'\n"] {
        let h = Home::new();
        h.config(config);
        h.run(&["init"]);
        h.commit("note.md", "first");
        let head = h.git(&["rev-parse", "HEAD"]);
        for (text, code) in [("first", 0), ("other session", 1)] {
            h.note("note.md", text);
            let status = h.git(&["status", "--porcelain"]);
            let out = h.call(&["adopt", "--", "note.md"], code).output().unwrap();
            let shown = if code == 0 { &out.stdout } else { &out.stderr };
            let shown = String::from_utf8_lossy(shown).into_owned();
            checked(out);
            let line = shown
                .lines()
                .find(|l| l.contains("cellar.sync = \"drive\""))
                .unwrap_or_else(|| panic!("setting not named: {shown}"));
            assert!(line.contains("nothing to adopt"), "{line}");
            assert_eq!(h.git(&["rev-parse", "HEAD"]), head);
            assert_eq!(h.git(&["status", "--porcelain"]), status);
        }
        h.expect(&["adopt", "--", "../outside.md"], 2);
        h.expect(&["adopt", "--"], 2);
    }
}

#[test]
fn a_vault_in_another_folder_names_the_missing_setting() {
    let a = Home::new();
    let notes = a.path().join("notes");
    let notes = notes.to_str().unwrap();
    let ready = a.run(&["init", notes]);
    assert!(ready.contains(&format!("set paths.cellar to {notes}")));
    let out = a.call(&["status"], 1).output().unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains(&format!("no vault at {}", a.root().display())),
        "{text}"
    );
    a.config(&format!("[paths]\ncellar = \"{notes}\"\n"));
    a.run(&["status"]);
}
