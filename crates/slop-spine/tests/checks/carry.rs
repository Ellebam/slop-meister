use super::*;

/// A branch with a tested version, and a default branch that others extend.
struct Line {
    w: World,
    main: PathBuf,
    tested: String,
}

fn write(repo: &Path, path: &str, text: &str) {
    let path = repo.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Its own lines for each path, so that Git recognizes a renamed file.
fn text(path: &str, first: &str, last: &str) -> String {
    let middle: String = (1..9).map(|n| format!("{path} {n}\n")).collect();
    format!("{first}\n{middle}{last}\n")
}

impl Line {
    fn new(profile: &str) -> Self {
        let w = World::new(profile);
        let main = w.home.join("main");
        w.git(&[
            "clone",
            "-q",
            w.remote.to_str().unwrap(),
            main.to_str().unwrap(),
        ]);
        let mut line = Self {
            w,
            main,
            tested: String::new(),
        };
        for path in ["old", "gone", "shared", "folder/a", "folder/b"] {
            write(&line.main, path, &text(path, "first", "last"));
        }
        line.land("Add files");
        line.merge("origin/main");
        let repo = &line.w.repo;
        write(repo, "shared", &text("shared", "branch", "last"));
        write(repo, "folder/new", "new\n");
        line.w.git(&["mv", "old", "renamed"]);
        line.w.git(&["rm", "-q", "gone"]);
        line.commit("Change files");
        line.test();
        line
    }
    fn on_main(&self, args: &[&str]) -> String {
        self.w
            .git(&[&["-C", self.main.to_str().unwrap()], args].concat())
    }
    /// Commits what stands in the clone of the default branch, and the branch fetches it.
    fn land(&self, message: &str) -> String {
        self.on_main(&["add", "-A"]);
        self.on_main(&["commit", "-qm", message]);
        self.on_main(&["push", "-q", "origin", "HEAD:main"]);
        self.w.git(&["fetch", "-q", "origin"]);
        self.on_main(&["rev-parse", "HEAD"])
    }
    fn grow(&self, path: &str) -> String {
        write(&self.main, path, "other\n");
        self.land("Change main")
    }
    fn commit(&self, message: &str) {
        self.w.git(&["add", "-A"]);
        self.w.git(&["commit", "-qm", message]);
    }
    fn merge(&self, from: &str) {
        self.w.git(&["merge", "-q", "--no-ff", "-m", "Merge", from]);
    }
    fn test(&mut self) {
        self.w.slop(&["candidate", "freeze"]);
        self.w.slop(&["spine", "gate"]);
        self.tested = self.w.git(&["rev-parse", "HEAD"]);
    }
    fn accepted(&self) {
        self.w.slop(&["candidate", "freeze"]);
        let report = self.w.slop(DELIVER);
        assert_eq!(report["pushed"], true);
        assert_eq!(
            report["workspaces"][0]["tests"]["gate"],
            "passed before the merge of main"
        );
        let head = self.w.git(&["rev-parse", "HEAD"]);
        let remote = self.w.git(&["ls-remote", "origin", "refs/heads/feature"]);
        assert!(remote.starts_with(&head));
    }
    /// Expects the reason, then goes back to the tested version.
    fn refused(&self, why: &str) {
        self.w.slop(&["candidate", "freeze"]);
        self.w.fails(DELIVER, why);
        self.w.absent();
        self.w.git(&["reset", "-q", "--hard", &self.tested]);
    }
}

#[test]
fn a_gate_counts_after_clean_merges_of_the_default_branch() {
    let line = Line::new("");
    line.grow("one");
    line.merge("origin/main");
    line.w
        .fails(DELIVER, "commit does not match frozen candidate");
    line.w.absent();
    line.accepted();
    // The gate ran once, so each later merge still counts from the same tested version.
    for path in ["two", "three"] {
        line.grow(path);
        line.merge("origin/main");
        line.accepted();
    }
    // Others may rename and delete files that the branch leaves alone.
    line.on_main(&["mv", "one", "moved"]);
    line.on_main(&["rm", "-q", "two"]);
    line.land("Move files");
    line.merge("origin/main");
    line.accepted();
}

#[test]
fn a_gate_from_before_the_commit_counts_after_a_merge() {
    let line = Line::new("");
    write(&line.w.repo, "late", "late\n");
    line.w.slop(&["candidate", "freeze"]);
    line.w.slop(&["spine", "gate"]);
    line.commit("Add late");
    // Without a merge this stays a new version.
    line.w.slop(&["candidate", "freeze"]);
    line.w.fails(DELIVER, "no merge of main came after");
    line.w.absent();
    line.grow("one");
    line.merge("origin/main");
    line.accepted();
}

#[test]
fn a_gate_does_not_count_after_changes_by_hand() {
    let mut line = Line::new("");
    let edit = |path: &str| {
        let repo = &line.w.repo;
        line.w
            .git(&["merge", "-q", "--no-ff", "--no-commit", "origin/main"]);
        write(repo, path, "by hand\n");
        line.commit("Merge");
    };
    line.grow("one");
    for path in ["one", "hidden", "change"] {
        edit(path);
        line.refused("holds a change that Git does not make by itself");
    }
    line.w
        .git(&["merge", "-q", "-s", "ours", "-m", "Merge", "origin/main"]);
    line.refused("holds a change that Git does not make by itself");

    // A later clean merge does not cover an edited one.
    edit("hidden");
    line.grow("two");
    line.merge("origin/main");
    line.refused("holds a change that Git does not make by itself");

    let after = "is no merge of main and came after the tested version";
    line.merge("origin/main");
    write(&line.w.repo, "later", "later\n");
    line.commit("Add later");
    line.refused(after);
    write(&line.w.repo, "between", "between\n");
    line.commit("Add between");
    line.merge("origin/main");
    line.refused(after);

    line.w
        .git(&["commit", "-q", "--amend", "-m", "Another message"]);
    line.merge("origin/main");
    line.refused("or the branch was rewritten");

    line.merge("origin/main");
    write(&line.w.repo, "change", "not committed");
    line.refused("uncommitted");
    line.merge("origin/main");
    write(&line.w.repo, "untracked", "not committed");
    line.w.slop(&["candidate", "freeze"]);
    line.w.fails(DELIVER, "commit the frozen tree first");
    line.w.absent();
    fs::remove_file(line.w.repo.join("untracked")).unwrap();

    // A push sends the real commit, so a local replacement proves nothing.
    write(&line.w.repo, "hidden", "by hand\n");
    line.commit("Add hidden");
    let real = line.w.git(&["rev-parse", "HEAD"]);
    line.w.git(&["reset", "-q", "--hard", &line.tested]);
    line.merge("origin/main");
    let clean = line.w.git(&["rev-parse", "HEAD"]);
    // Keep the real checkout clean so the check reaches the merge history.
    line.w.git(&["reset", "-q", "--hard", &real]);
    line.w.git(&["replace", &real, &clean]);
    line.refused(after);
    line.w.git(&["replace", "-d", &real]);
    line.merge("origin/main");

    // The same merge with its own gate passes.
    line.test();
    assert_eq!(line.w.slop(DELIVER)["pushed"], true);
}

#[test]
fn a_gate_does_not_count_when_both_sides_changed_a_file() {
    let line = Line::new("");
    let start = line.on_main(&["rev-parse", "HEAD"]);
    let again = || {
        line.on_main(&["reset", "-q", "--hard", &start]);
        line.on_main(&["push", "-qf", "origin", "HEAD:main"]);
    };
    // Git merges the first two without a conflict.
    let far = |path: &str| write(&line.main, path, &text(path, "first", "main"));
    for path in ["shared", "old"] {
        far(path);
        line.land("Change a shared file");
        line.merge("origin/main");
        line.refused(&format!("main and the branch both changed {path}"));
        again();
    }
    // The same deletion on both sides, and a rename of a file that the branch changed.
    line.on_main(&["rm", "-q", "gone"]);
    line.land("Delete");
    line.merge("origin/main");
    line.refused("both changed gone");
    again();
    line.on_main(&["mv", "shared", "elsewhere"]);
    line.land("Rename");
    line.merge("origin/main");
    line.refused("both changed shared");
    again();
    // Main took its change back, but the first merge already mixed the file.
    far("shared");
    line.land("Change");
    line.merge("origin/main");
    line.on_main(&["revert", "--no-edit", "HEAD"]);
    line.grow("one");
    line.merge("origin/main");
    line.refused("both changed shared");
    again();
    // Git stops at a new file in a folder that main renamed, although no file is on both sides.
    line.on_main(&["mv", "folder", "place"]);
    line.land("Rename a folder");
    let merge = line
        .w
        .cmd("git")
        .args(["merge", "-q", "--no-ff", "origin/main"])
        .output()
        .unwrap();
    assert!(!merge.status.success(), "{merge:?}");
    line.commit("Merge");
    let stopped = "Git cannot make it without a conflict";
    line.refused(stopped);
    // With this setting a newer Git leaves the file behind without a word, but Git 2.39 stops here too.
    // So the test makes that merge itself, the same with every Git.
    line.w.git(&["config", "merge.renames", "false"]);
    line.w
        .git(&["checkout", "-q", "origin/main", "--", "place"]);
    line.w.git(&["rm", "-q", "folder/a", "folder/b"]);
    let tree = line.w.git(&["write-tree"]);
    let parents = ["-p", "HEAD", "-p", "origin/main"];
    let merge = line
        .w
        .git(&[&["commit-tree", &tree, "-m", "Merge"][..], &parents].concat());
    line.w.git(&["reset", "-q", "--hard", &merge]);
    assert_eq!(fs::read_dir(line.w.repo.join("folder")).unwrap().count(), 1);
    line.refused(stopped);
}

#[test]
fn a_gate_counts_only_after_the_newest_default_branch() {
    let line = Line::new("");
    let git = |args: &[&str]| line.w.git(args);
    let older = line.grow("one");
    let newest = line.grow("two");
    let old = "does not merge the newest fetched origin/main";
    line.merge(&older);
    line.refused(old);

    git(&["checkout", "-qb", "topic", &older]);
    write(&line.w.repo, "topic", "topic\n");
    line.commit("Add topic");
    let topic = git(&["rev-parse", "HEAD"]);
    git(&["checkout", "-q", "feature"]);
    line.merge("topic");
    line.refused(old);
    let other = "brings in a commit that is not on main";
    line.merge("topic");
    line.merge("origin/main");
    line.refused(other);
    git(&["merge", "-q", "-m", "Merge", "topic", "origin/main"]);
    line.refused("is no merge of main");

    // A changed local name does not make another branch the default branch.
    git(&["update-ref", "refs/remotes/origin/main", &topic]);
    line.merge("topic");
    line.refused(other);
    git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    line.merge(&newest);
    line.refused("origin/main is not fetched");

    // The other branch lands later, but its own commits were never the default branch.
    line.on_main(&["fetch", "-q", line.w.repo.to_str().unwrap(), "topic"]);
    line.on_main(&["merge", "-q", "--no-ff", "-m", "Land topic", "FETCH_HEAD"]);
    line.on_main(&["push", "-q", "origin", "HEAD:main"]);
    git(&["fetch", "-q", "origin"]);
    line.merge("topic");
    line.merge("origin/main");
    line.refused(other);
    line.merge("origin/main");
    line.accepted();
}

#[test]
fn a_gate_does_not_count_over_two_common_starts() {
    let line = Line::new("");
    line.on_main(&["fetch", "-q", line.w.repo.to_str().unwrap(), "feature"]);
    line.grow("one");
    line.merge("origin/main");
    line.w.slop(&["candidate", "freeze"]);
    line.w.slop(&["spine", "gate"]);
    line.on_main(&["merge", "-q", "--no-ff", "-m", "Land", "FETCH_HEAD"]);
    line.grow("two");
    line.merge("origin/main");
    line.w.slop(&["candidate", "freeze"]);
    line.w.fails(DELIVER, "more than one common start");
    line.w.absent();
}

#[test]
fn a_merge_needs_a_green_record_of_this_session() {
    let line = Line::new("");
    line.grow("one");
    line.merge("origin/main");
    line.w.slop(&["candidate", "freeze"]);
    let path = line.w.dir.join("gate.json");
    let gate: Value = state::load(&path).unwrap();
    let another = "it belongs to another session, folder or profile";
    for (field, value, why) in [
        ("code", json!(1), "failed gate record"),
        ("owner", json!("other"), another),
        ("run", json!("other"), another),
        ("kind", json!("bench"), "foreign gate record"),
        ("candidate", json!("other"), "is no merge of main"),
    ] {
        let mut changed = gate.clone();
        changed[field] = value;
        state::save(&path, &changed).unwrap();
        line.w.fails(DELIVER, why);
    }
    fs::write(&path, "{").unwrap();
    line.w.fails(DELIVER, "missing or invalid gate.json");
    fs::remove_file(&path).unwrap();
    line.w.fails(DELIVER, "gate not run");
    line.w.absent();
    state::save(&path, &gate).unwrap();
    line.accepted();
}

#[test]
fn a_merge_keeps_the_depth_and_the_other_proof() {
    let line = Line::new(
        "mutation={command=['test','-f','change'],timeout_s=10}\n[profile.default]\nstability='high'",
    );
    line.grow("one");
    line.merge("origin/main");
    line.w.slop(&["candidate", "freeze"]);
    // The gate counts, and the proof of an independent tester is still missing.
    line.w.fails(DELIVER, "tester not run");
    let path = line.w.dir.join("gate.json");
    let mut gate: Value = state::load(&path).unwrap();
    gate["depth"] = json!("standard");
    state::save(&path, &gate).unwrap();
    line.w.fails(DELIVER, "gate requires mutation depth");
    line.w.absent();
}

#[test]
fn a_merge_does_not_keep_the_benchmark() {
    let line = Line::new(
        "benchmark={command=['true'],timeout_s=10}\n[profile.default]\nperformance='high'",
    );
    line.w.slop(&["spine", "bench"]);
    line.grow("one");
    line.merge("origin/main");
    line.w.slop(&["candidate", "freeze"]);
    line.w.fails(DELIVER, "foreign bench record");
    line.w.absent();
    line.w.slop(&["spine", "bench"]);
    line.accepted();
}

#[test]
fn a_clean_merge_keeps_its_record_with_local_grafts() {
    let line = Line::new("");
    line.grow("one");
    line.merge("origin/main");
    let head = line.w.git(&["rev-parse", "HEAD"]);
    let graft = format!("{head} {}\n", line.tested);
    write(&line.w.repo, ".git/info/grafts", &graft);
    line.accepted();
}
