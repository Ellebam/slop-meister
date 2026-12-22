use super::*;

const QUIET: &str = "[profile.default.end_reviewer]\nenabled=false";

#[test]
fn push_stays_on_the_checked_address() {
    let w = World::new(QUIET);
    let saved = w.remote.to_str().unwrap();
    let other = w.home.join("other.git");
    let other = other.to_str().unwrap();
    w.git(&["clone", "--bare", saved, other]);
    let tip = |repo| w.git(&["ls-remote", repo, "refs/heads/feature"]);
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    // Git would send a push to the plain saved address to the other repository.
    let prefix = saved.strip_suffix(".git").unwrap();
    w.git(&["config", &format!("url.{saved}.insteadOf"), "alias:"]);
    w.git(&["config", &format!("url.{other}.pushInsteadOf"), prefix]);
    w.git(&["remote", "set-url", "origin", "alias:"]);
    // Another process changes the push address during the first remote read.
    script(
        &w.home.join("bin/git"),
        &format!(
            r#"if test "$1" = ls-remote; then /usr/bin/git remote set-url --push origin {other}; fi
exec /usr/bin/git "$@""#
        ),
    );
    assert_eq!(w.slop(DELIVER)["pushed"], true);
    fs::remove_file(w.home.join("bin/git")).unwrap();
    w.git(&["config", "--unset", &format!("url.{other}.pushInsteadOf")]);
    assert!(tip(saved).starts_with(&w.git(&["rev-parse", "HEAD"])));
    assert_eq!(tip(other), "");
}

#[test]
fn rule_files_ship_project_text_only() {
    let w = World::new(QUIET);
    let rules = w.repo.join("AGENTS.md");
    let delivered = "# Rules\n\n---\nFollow the launcher in this session.\n```sh\nrun\n```\n";
    let commit = |text: &str| {
        w.git(&["update-index", "--no-skip-worktree", "AGENTS.md"]);
        fs::write(&rules, text).unwrap();
        w.git(&["commit", "-am", "Change rules"]);
        w.git(&["update-index", "--skip-worktree", "AGENTS.md"]);
        fs::write(&rules, delivered).unwrap();
        w.git(&["rev-parse", "HEAD"])
    };
    let ready = || {
        w.slop(&["candidate", "freeze"]);
        w.slop(&["spine", "gate"]);
        assert_eq!(w.slop(DELIVER)["pushed"], true);
    };
    let refused = |id: &str| {
        w.fails(DELIVER, &format!("delivered configuration changed in {id}"));
        w.git(&["reset", "--soft", "HEAD~"]);
        w.git(&["reset", "-q"]);
    };
    // The push repository stays behind the start commit, at the old text.
    fs::write(&rules, "The old project rule.\n").unwrap();
    w.git(&["add", "AGENTS.md"]);
    w.git(&["commit", "-m", "Add rules"]);
    w.git(&["push", "origin", "HEAD:main"]);
    let start = commit("The project rule.\n");
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["baseline"] = json!(start);
    state::save(&path, &launch).unwrap();
    refused(&commit("The old project rule.\n"));
    refused(&commit(&format!("{delivered}One corrected line.\n")));
    w.absent();
    ready();
    commit("# Rules\n\n---\nThe corrected project rule.\n```sh\ncheck\n```\n");
    ready();
    // A new default branch brings its own version.
    w.git(&["update-index", "--no-skip-worktree", "AGENTS.md"]);
    w.git(&["checkout", "-qf", "-b", "next", &start]);
    let next = commit("The next project rule.\n");
    w.git(&["push", "origin", "next:main"]);
    w.git(&["update-index", "--no-skip-worktree", "AGENTS.md"]);
    w.git(&["checkout", "-qf", "feature"]);
    w.git(&["merge", "-q", "-X", "theirs", "-m", "Merge main", &next]);
    w.git(&["update-index", "--skip-worktree", "AGENTS.md"]);
    fs::write(&rules, delivered).unwrap();
    ready();
}
