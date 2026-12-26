use super::*;

fn tested() -> World {
    let w = World::new("");
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    w
}

#[test]
fn the_frozen_tree_must_be_committed() {
    let w = World::new("");
    fs::write(w.repo.join("change"), "two").unwrap();
    w.git(&["add", "change"]);
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    let tree = w.git(&["write-tree"]);
    let preview = w.git(&["commit-tree", &tree, "-p", "main", "-m", "Preview"]);
    w.git(&["replace", "HEAD", &preview]);
    w.fails(DELIVER, "uncommitted");
    w.absent();
}

#[test]
fn a_direct_child_keeps_its_real_parent() {
    let w = tested();
    w.git(&["commit", "--allow-empty", "-m", "Commit the frozen tree"]);
    let head = w.git(&["rev-parse", "HEAD"]);
    let main = w.git(&["rev-parse", "main"]);
    fs::write(w.repo.join(".git/info/grafts"), format!("{head} {main}\n")).unwrap();
    assert_eq!(w.slop(DELIVER)["sha"], head);
    assert!(
        w.git(&["ls-remote", "origin", "refs/heads/feature"])
            .starts_with(&head)
    );
}

#[test]
fn check_the_rules_in_intermediate_commits() {
    let w = World::new("");
    fs::write(w.repo.join("AGENTS.md"), "Local instructions").unwrap();
    w.git(&["add", "AGENTS.md"]);
    w.git(&["commit", "-m", "Add instructions"]);
    let added = w.git(&["rev-parse", "HEAD"]);
    w.git(&["revert", "--no-edit", "HEAD"]);
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    w.git(&["replace", &added, "HEAD~2"]);
    w.fails(
        DELIVER,
        &format!("delivered configuration changed in {added}"),
    );
    w.absent();
}

#[test]
fn status_checks_the_session_worktree() {
    let w = tested();
    let clean = w.home.join("clean");
    w.git(&["clone", "-q", ".", clean.to_str().unwrap()]);
    w.git(&["config", "core.worktree", clean.to_str().unwrap()]);
    fs::write(w.repo.join("change"), "two").unwrap();
    w.fails(DELIVER, "uncommitted");
    w.absent();
    fs::write(w.repo.join("change"), "one").unwrap();
    w.git(&["config", "core.worktree", w.home.to_str().unwrap()]);
    assert_eq!(w.slop(DELIVER)["pushed"], true);
}

#[test]
fn a_moved_branch_cannot_supply_another_commits_record() {
    let w = tested();
    w.git(&["branch", "tested"]);
    w.git(&["reset", "--hard", "main"]);
    script(
        &w.home.join("bin/git"),
        r#"if test "$1" = ls-remote && test ! -f "$HOME/moved"; then
    /usr/bin/git reset -q --hard tested
    touch "$HOME/moved"
fi
exec /usr/bin/git "$@""#,
    );
    w.fails(DELIVER, "commit does not match frozen candidate");
    assert!(w.home.join("moved").exists());
    w.absent();
}

#[test]
fn the_tag_object_itself_must_match_the_checked_commit() {
    let w = tested();
    // Model successive answers without creating a tag or writing to the remote.
    script(
        &w.home.join("bin/git"),
        r#"case "$*" in
"rev-parse --verify --end-of-options refs/tags/v1.0.0-test^{commit}") exec /usr/bin/git rev-parse HEAD ;;
"rev-parse --verify --end-of-options refs/tags/v1.0.0-test") exec /usr/bin/git rev-parse main ;;
push*) exit 1 ;;
*) exec /usr/bin/git "$@" ;;
esac"#,
    );
    w.fails(
        &["deliver", "--push-only", "--tag", "v1.0.0-test"],
        "tag not at HEAD",
    );
    w.absent();
}

#[test]
fn push_names_the_object_even_when_a_branch_has_its_name() {
    let w = tested();
    let head = w.git(&["rev-parse", "HEAD"]);
    w.git(&["branch", &head, "main"]);
    assert_eq!(w.slop(DELIVER)["sha"], head);
    assert!(
        w.git(&["ls-remote", "origin", "refs/heads/feature"])
            .starts_with(&head)
    );
}

#[test]
fn a_replacement_does_not_change_the_checked_tree() {
    let w = tested();
    let head = w.git(&["rev-parse", "HEAD"]);
    w.git(&["replace", "HEAD", "main"]);
    assert_eq!(w.slop(DELIVER)["sha"], head);
    assert!(
        w.git(&["ls-remote", "origin", "refs/heads/feature"])
            .starts_with(&head)
    );
}

#[test]
fn gate_setup_checks_the_files_in_its_own_checkout() {
    let w = World::new(
        r#"mutation={setup=['sh','-ec','git config core.worktree "$HOME/work" && echo two > change'],command=['test','-f','change'],timeout_s=10}
[profile.default]
stability='high'"#,
    );
    w.slop(&["candidate", "freeze"]);
    w.fails(&["spine", "gate"], "changed the frozen tree");
}
