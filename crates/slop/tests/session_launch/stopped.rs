use super::*;

const TOOL: [&str; 4] = ["--tool", "codex", "--model", "gpt-6.2-sol"];

fn world(name: &str) -> World {
    let mut t = World::new(name);
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    t
}
fn next(t: &World, mark: &str) -> String {
    let link = t.home.join(".local/share/slop/current");
    let previous = link.with_file_name("previous");
    let _ = fs::remove_file(&previous);
    symlink(fs::read_link(&link).unwrap(), previous).unwrap();
    fs::remove_file(link).unwrap();
    let script = format!("#!/bin/sh\n# {mark}\nexec \"$TEST_SLOP\" \"$@\"\n");
    release(&t.home, script.as_bytes(), true)
}
fn references(t: &World) -> Vec<PathBuf> {
    let dir = t.home.join(".local/state/slop/launch-refs");
    let rows = dir.read_dir().into_iter().flatten();
    rows.map(|e| e.unwrap().path()).collect()
}
/// The records of a worker that never started, as a launch leaves them that ended before.
fn unstart(t: &World) {
    let _ = fs::remove_file(t.state.join("live"));
    let config = t.config(&t.ws);
    fs::remove_file(config.join("pending.json")).unwrap();
    fs::remove_dir_all(t.home.join(".local/state/slop/launch")).unwrap();
    let name = t.ws.file_name().unwrap().to_str().unwrap();
    for ext in ["orca", "command", "md", "tier", "run"] {
        let _ = fs::remove_file(t.state.join(format!("{name}.{ext}")));
    }
}

#[test]
fn update_leaves_only_used_releases() {
    let t = world("slopmeister-cleanup");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    let releases = t.home.join(".local/share/slop/releases");
    let used = read(t.config(&t.ws).join("state.json"))["release"].clone();
    let old = next(&t, "old");
    let previous = next(&t, "previous");
    let current = next(&t, "current");
    // An older program wrote the release into the reference, and a removed workspace left one behind.
    let known = references(&t).remove(0);
    let mut row = read(&known);
    row["release"] = json!(old);
    put(&known, row.to_string());
    let gone = t.root.join("gone");
    row["workspace"] = json!(gone);
    put(
        known.with_file_name(format!("{}.1.1.json", sha256(path(&gone).as_bytes()))),
        row.to_string(),
    );
    let _ = fs::remove_file(t.home.join(".local/state/slop/launch-index.json"));
    let day = std::time::Duration::from_secs(86400);
    for entry in releases.read_dir().unwrap() {
        let dir = fs::File::open(entry.unwrap().path()).unwrap();
        dir.set_modified(std::time::SystemTime::now() - day)
            .unwrap();
    }
    let young = release(&t.home, b"young", false);
    let kept = || {
        let rows = releases.read_dir().unwrap();
        let mut rows: Vec<_> = rows
            .map(|e| json!(e.unwrap().file_name().to_str()))
            .collect();
        rows.sort_by_key(Value::to_string);
        rows
    };
    let all = kept();
    assert_eq!(all.len(), 5);

    // Nobody can tell what this workspace uses, so every release stays and the reply names it.
    let state = t.config(&t.ws).join("state.json");
    let saved = text(&state);
    put(&state, "{");
    let reply = t.reply(&t.home, &["update", "--rollback"]);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(kept(), all);

    put(&state, saved);

    // Only a folder that is not found is gone. Any other error keeps every release.
    let file = t.root.join("file");
    put(&file, "");
    let hidden = file.join("workspace");
    row["workspace"] = json!(hidden);
    let name = format!("{}.1.1.json", sha256(path(&hidden).as_bytes()));
    put(known.with_file_name(&name), row.to_string());
    let other = t.reply(&t.home, &["update", "--rollback"]);
    assert_eq!(other["ok"], true, "{other}");
    assert_eq!(kept(), all);
    fs::remove_file(known.with_file_name(name)).unwrap();

    let last = t.reply(&t.home, &["update", "--rollback"]);
    assert_eq!(last["ok"], true, "{last}");
    let mut wanted = vec![used, json!(previous), json!(current), json!(young)];
    wanted.sort_by_key(Value::to_string);
    assert_eq!(kept(), wanted);
    let message = reply["message"].as_str().unwrap();
    assert!(message.contains(path(&t.ws)), "{reply}");
}

#[test]
fn a_reference_cannot_contradict_the_state() {
    let t = world("slopmeister-once");
    let index = t.home.join(".local/state/slop/launch-index.json");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    assert!(!index.exists());
    let state = t.config(&t.ws).join("state.json");
    let known = references(&t).remove(0);
    let new = read(&known);
    assert_eq!(new.get("release"), None, "{new}");
    let saved = read(&state)["release"].clone();
    let release = next(&t, "next");
    let _ = fs::remove_file(t.state.join("live"));
    let again = t.launch(&[&TOOL[..], &["--redispatch"]].concat());
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(read(&state)["release"], saved);
    assert_eq!(read(&known), new);
    // An older program wrote a copy and compares it with the state, so the copy follows the state.
    let mut used = new.clone();
    used["release"] = saved.clone();
    let mut wrong = new.clone();
    wrong["release"] = json!(release);
    put(&known, wrong.to_string());
    let _ = fs::remove_file(t.state.join("live"));
    let again = t.launch(&[&TOOL[..], &["--redispatch"]].concat());
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(read(&state)["release"], saved);
    assert_eq!(read(&known), used);
    // A restored folder has another inode and gets another reference, but the older program stays.
    let aside = t.root.join("aside");
    fs::rename(&t.ws, &aside).unwrap();
    let copy = t
        .cmd(&t.root, "cp")
        .arg("-a")
        .args([&aside, &t.ws])
        .status();
    assert!(copy.unwrap().success());
    let _ = fs::remove_file(t.state.join("live"));
    let again = t.launch(&[&TOOL[..], &["--redispatch"]].concat());
    assert_eq!(again["ok"], true, "{again}");
    let known = {
        let mut rows = references(&t);
        assert!(rows.len() == 1 && rows[0] != known, "{rows:?}");
        rows.remove(0)
    };
    assert_eq!(read(&known)["release"], saved);
    // An index of an older program would let that program remove the release of the upgrade.
    put(&index, r#"{"version":1,"refs":{}}"#);
    let again = t.launch(&[&TOOL[..], &["--redispatch", "--upgrade"]].concat());
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(read(&state)["release"], release);
    assert_eq!(read(&known)["release"], release);
    assert!(!index.exists());
}

#[test]
fn a_restart_without_its_release_names_the_upgrade() {
    let t = world("slopmeister-gone");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    let state = t.config(&t.ws).join("state.json");
    let saved = read(&state)["release"].clone();
    let release = next(&t, "next");
    let releases = t.home.join(".local/share/slop/releases");
    fs::remove_dir_all(releases.join(saved.as_str().unwrap())).unwrap();
    let refused = t.launch(&[&TOOL[..], &["--redispatch"]].concat());
    let error = refused["error"].as_str().unwrap_or_default();
    assert!(error.contains("--redispatch --upgrade"), "{refused}");
    assert_eq!(read(&state)["release"], saved);
    let again = t.launch(&[&TOOL[..], &["--redispatch", "--upgrade"]].concat());
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(read(&state)["release"], release);
}

#[test]
fn an_upgrade_after_a_stopped_one_goes_on_to_the_newer_release() {
    let t = world("slopmeister-newer");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    let store = t.root.join("codex/config.toml");
    let trusted = text(&store);
    let upgrade = [&TOOL[..], &["--redispatch", "--upgrade"]].concat();
    // Each upgrade stopped before the trust, so Codex still trusts the hook of the first release.
    for mark in ["second", "third", "fourth"] {
        next(&t, mark);
        let done = t.launch(&upgrade);
        assert_eq!(done["ok"], true, "{mark} {done}");
        assert_ne!(text(&store), trusted);
        put(&store, &trusted);
    }
    // A hook that no release of this workspace delivered is never replaced.
    let hash = trusted.split("trusted_hash = '").nth(1).unwrap();
    let foreign = trusted.replace(hash.split('\'').next().unwrap(), "sha256:foreign");
    put(&store, &foreign);
    let refused = t.launch(&upgrade);
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(text(&store), foreign);
}

/// An older release wrote the hook file without the turn end check, and nobody trusts that hook.
#[test]
fn a_stopped_upgrade_finishes_with_an_older_hook_file() {
    let t = world("slopmeister-older");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    let file = t.ws.join(".codex/hooks.json");
    let mut hooks = read(&file);
    hooks["hooks"].as_object_mut().unwrap().remove("Stop");
    let hooks = format!("{hooks}\n");
    fs::write(&file, &hooks).unwrap();
    let state = t.config(&t.ws).join("state.json");
    let mut saved = read(&state);
    saved["files"][".codex/hooks.json"][0] = json!(sha256(hooks.as_bytes()));
    put(&state, saved.to_string());
    let store = t.root.join("codex/config.toml");
    let trusted = text(&store);
    let start = trusted.find(&format!("\n[hooks.state.\"{}:stop:", path(&file)));
    let (head, tail) = trusted.split_at(start.unwrap());
    let rest = tail[1..].find("\n[").map_or("", |end| &tail[end + 1..]);
    put(&store, format!("{head}{rest}"));
    finish_upgrade(&t);
    assert!(!text(&store).contains(":stop:"));
}

fn finish_upgrade(t: &World) {
    let store = t.root.join("codex/config.toml");
    let state = t.config(&t.ws).join("state.json");
    let files = [".codex/hooks.json", ".codex/config.toml"].map(|f| t.ws.join(f));
    let trusted = text(&store);
    let before = files.each_ref().map(text);
    next(t, "next");
    let upgrade = [&TOOL[..], &["--redispatch", "--upgrade"]].concat();
    let done = t.launch(&upgrade);
    assert_eq!(done["ok"], true, "{done}");
    let (after, rotated) = (text(&state), text(&store));
    assert_ne!(trusted, rotated);
    // The upgrade stopped after its state, before some or all of its files and before the trust.
    for written in 0..=files.len() {
        put(&store, &trusted);
        put(&state, &after);
        for (file, old) in files.iter().zip(&before).skip(written) {
            fs::write(file, old).unwrap();
        }
        let again = t.launch(&upgrade);
        assert_eq!(again["ok"], true, "{written} {again}");
        assert_eq!(text(&store), rotated, "{written}");
    }
    // A hook that somebody else changed is never rewritten or trusted.
    put(&store, &trusted);
    fs::write(&files[0], before[0].replace("hook", "hack")).unwrap();
    let refused = t.launch(&upgrade);
    let error = refused["error"].as_str().unwrap_or_default();
    assert!(error.contains(".codex/hooks.json"), "{refused}");
    assert_eq!(text(&store), trusted);
}

#[test]
fn a_failed_companion_leaves_nothing_behind() {
    let t = world("slopmeister-companion");
    let second = t.target("companion");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    let real = t.cmd(&t.home, "sh").args(["-c", "command -v git"]).output();
    let real = String::from_utf8(real.unwrap().stdout).unwrap();
    // The companion exists when Git refuses its exclude file.
    executable(
        t.tools.join("git"),
        format!(
            "#!/bin/sh\ncase \"$PWD $*\" in *companion*core.excludesFile*exclude) exit 1;; esac\nexec {} \"$@\"\n",
            real.trim()
        ),
    );
    let add = ["workspace", "repository", "add", "--workspace"];
    let add = [&add[..], &[path(&t.ws), "--repo", path(&second)]].concat();
    let failed = t.reply(&t.home, &add);
    assert_eq!(failed["ok"], false, "{failed}");
    fs::remove_file(t.tools.join("git")).unwrap();
    assert!(!t.ws.join(".slopmeister-repos/companion").exists());
    let branches = t.git(&second, &["branch", "--format=%(refname:short)"]);
    assert_eq!(branches, "main");
    assert_eq!(references(&t).len(), 1);
    let added = t.ok(&t.home, &add);
    assert_eq!(added["repositories"].as_array().unwrap().len(), 2);

    // A repeated launch looks for work in every member before it removes one.
    unstart(&t);
    let companion = t.ws.join(".slopmeister-repos/companion");
    put(companion.join("untracked.txt"), "work");
    let launch = [&TOOL[..], &["--repository", path(&second)]].concat();
    let kept = t.launch(&launch);
    let error = kept["error"].as_str().unwrap_or_default();
    assert!(error.contains("untracked.txt"), "{kept}");
    assert!(companion.join("untracked.txt").exists() && t.ws.join("AGENTS.md").exists());
    fs::remove_file(companion.join("untracked.txt")).unwrap();
    // Work that appears in the primary while Git removes the companion stays too.
    let late = t.ws.join("late.txt");
    executable(
        t.tools.join("git"),
        format!(
            "#!/bin/sh\ncase \"$*\" in *\"worktree remove\"*companion) echo work > '{}';; esac\nexec {} \"$@\"\n",
            path(&late),
            real.trim()
        ),
    );
    let kept = t.launch(&launch);
    let error = kept["error"].as_str().unwrap_or_default();
    assert!(error.contains("late.txt") && late.exists(), "{kept}");
    fs::remove_file(t.tools.join("git")).unwrap();
    fs::remove_file(late).unwrap();
    let again = t.launch(&launch);
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(references(&t).len(), 2);
}

#[test]
fn a_stopped_launch_finishes_with_the_same_command() {
    let t = world("slopmeister-again");
    let name = t.ws.file_name().unwrap().to_str().unwrap();
    put(t.repo.join("tracked.txt"), "content");
    t.git(&t.repo, &["add", "."]);
    t.git(&t.repo, &["commit", "-m", "Add a file"]);
    // Git made the worktree, and nothing else was written.
    let add = ["worktree", "add", "--no-checkout", "-b", name, path(&t.ws)];
    t.git(&t.repo, &add);
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    // Everything was written, but no worker started.
    unstart(&t);
    let second = t.launch(&TOOL);
    assert_eq!(second["ok"], true, "{second}");
    // Every kind of work keeps the folder, and the refusal names it.
    unstart(&t);
    let keep = |file: &str| {
        let kept = t.launch(&TOOL);
        let error = kept["error"].as_str().unwrap_or_default();
        assert!(error.contains(file), "{file} {kept}");
        assert!(t.ws.is_dir());
    };
    // A terminal can exist from the first of these files on, and a claim holds an issue.
    let config = t.config(&t.ws);
    for file in ["pending.json", "issue.json"] {
        slop_core::api::state::save(&config.join(file), &json!({})).unwrap();
        keep("workspace exists");
        fs::remove_file(config.join(file)).unwrap();
    }
    put(t.ws.join("untracked.txt"), "work");
    keep("untracked.txt");
    fs::remove_file(t.ws.join("untracked.txt")).unwrap();
    put(t.repo.join(".git/info/exclude"), "ignored.txt\n");
    put(t.ws.join("ignored.txt"), "work");
    keep("ignored.txt");
    fs::remove_file(t.ws.join("ignored.txt")).unwrap();
    put(t.ws.join("saved.txt"), "one");
    t.git(&t.ws, &["add", "saved.txt"]);
    t.git(&t.ws, &["commit", "-m", "Save work"]);
    keep(name);
    t.git(&t.repo, &["merge", "-q", "--ff-only", name]);
    t.git(&t.ws, &["update-index", "--assume-unchanged", "saved.txt"]);
    put(t.ws.join("saved.txt"), "two");
    keep("saved.txt");
}

#[test]
fn a_repeated_launch_keeps_work_that_status_does_not_show() {
    let t = world("slopmeister-kept");
    let name = t.ws.file_name().unwrap().to_str().unwrap();
    put(t.repo.join("tracked.txt"), "content");
    put(t.repo.join("other.txt"), "content");
    t.git(&t.repo, &["add", "."]);
    t.git(&t.repo, &["commit", "-m", "Add files"]);
    let add = ["worktree", "add", "--no-checkout", "-b", name, path(&t.ws)];
    t.git(&t.repo, &add);
    t.git(&t.ws, &["read-tree", "HEAD"]);
    t.git(&t.ws, &["checkout-index", "--all"]);
    let keep = |word: &str| {
        let kept = t.launch(&TOOL);
        let error = kept["error"].as_str().unwrap_or_default();
        assert!(error.contains(word), "{word} {kept}");
        assert!(t.ws.is_dir());
    };
    t.git(&t.ws, &["rm", "-q", "tracked.txt"]);
    keep("tracked.txt");
    t.git(&t.ws, &["reset", "-q", "--hard"]);
    // Only the history of the worktree names this commit.
    t.git(&t.ws, &["commit", "-q", "--allow-empty", "-m", "Save work"]);
    t.git(&t.ws, &["reset", "-q", "--hard", "HEAD~1"]);
    keep("reflog");
}

/// Somebody saves a file after the last look, just before Git removes the worktree.
#[test]
fn a_file_that_appears_before_the_removal_stays() {
    let t = world("slopmeister-moment");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    unstart(&t);
    let real = t.cmd(&t.home, "sh").args(["-c", "command -v git"]).output();
    let real = String::from_utf8(real.unwrap().stdout).unwrap();
    executable(
        t.tools.join("git"),
        format!(
            "#!/bin/sh\ncase \"$*\" in *\"worktree remove\"*) echo work > \"$TEST_WS/late.txt\";; esac\nexec {} \"$@\"\n",
            real.trim()
        ),
    );
    let kept = t.launch(&TOOL);
    assert_eq!(kept["ok"], false, "{kept}");
    assert_eq!(text(t.ws.join("late.txt")), "work\n");
}

#[test]
fn a_stopped_removal_finishes_with_the_same_command() {
    let t = world("slopmeister-removal");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    fs::remove_file(t.state.join("live")).unwrap();
    // Git removed the worktree, and the launch reference is still there.
    t.git(&t.repo, &["worktree", "remove", "--force", path(&t.ws)]);
    let removed = t.ok(&t.home, &["workspace", "remove", path(&t.ws)]);
    assert_eq!(removed["removed"], true, "{removed}");
    assert!(references(&t).is_empty());

    // Only the folder is gone. Git still lists the worktree.
    t.git(&t.repo, &["branch", "-D", "slopmeister-removal"]);
    let again = t.launch(&TOOL);
    assert_eq!(again["ok"], true, "{again}");
    fs::remove_file(t.state.join("live")).unwrap();
    fs::remove_dir_all(&t.ws).unwrap();
    let removed = t.ok(&t.home, &["workspace", "remove", path(&t.ws)]);
    assert_eq!(removed["removed"], true, "{removed}");
    assert!(references(&t).is_empty());
    let listed = t.git(&t.repo, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains(path(&t.ws)), "{listed}");
}

#[test]
fn an_update_waits_for_a_launch_that_takes_a_release() {
    let t = world("slopmeister-hold");
    next(&t, "next");
    // A launch shares this lock from the check of its release until its state names it.
    let file = t.home.join(".local/share/slop/update.lock");
    let held = slop_core::api::lock::Lock::acquire_shared(&file).unwrap();
    let releases = t.home.join(".local/share/slop/releases");
    let count = || releases.read_dir().unwrap().count();
    let before = count();
    std::thread::scope(|s| {
        let update = s.spawn(|| t.reply(&t.home, &["update", "--rollback"]));
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert!(!update.is_finished(), "{:?}", update.join());
        assert_eq!(count(), before);
        drop(held);
        let update = update.join().unwrap();
        assert_eq!(update["ok"], true, "{update}");
    });
}

#[test]
fn a_launch_writes_nothing_while_an_update_holds_the_releases() {
    let t = world("slopmeister-busy");
    let file = t.home.join(".local/share/slop/update.lock");
    let held = slop_core::api::lock::Lock::acquire(&file).unwrap();
    let refused = t.launch(&TOOL);
    let error = refused["error"].as_str().unwrap_or_default();
    assert!(error.contains("update.lock"), "{refused}");
    assert!(!t.ws.exists() && references(&t).is_empty());
    drop(held);
    let again = t.launch(&TOOL);
    assert_eq!(again["ok"], true, "{again}");
}

/// The folder of the launch references cannot be used, so the restart fails after the stop.
fn failed_restart(name: &str, extra: &[&str]) {
    let t = world(name);
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    next(&t, "next");
    let refs = t.home.join(".local/state/slop/launch-refs");
    let mode = |mode| fs::set_permissions(&refs, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o755);
    let args = [&TOOL[..], &["--redispatch"], extra].concat();
    let failed = t.launch(&args);
    let error = failed["error"].as_str().unwrap_or_default();
    let parts = [
        "unsafe state directory",
        "previous worker stopped, no terminal started",
        "retry: ikarus launch",
        "--redispatch",
    ];
    for part in parts.iter().chain(extra) {
        assert!(error.contains(part), "{part} {failed}");
    }
    assert!(!t.state.join("live").exists());
    // The next failure has no worker to stop, and it still names the way on.
    let failed = t.launch(&args);
    let error = failed["error"].as_str().unwrap_or_default();
    assert!(error.contains("previous worker stopped"), "{failed}");
    mode(0o700);
    let again = t.launch(&args);
    assert_eq!(again["ok"], true, "{again}");
}

#[test]
fn a_failed_restart_names_the_stop_and_the_command() {
    failed_restart("slopmeister-restart", &[]);
}

#[test]
fn a_failed_upgrade_names_the_stop_and_the_command() {
    failed_restart("slopmeister-raise", &["--upgrade"]);
}

#[test]
fn a_restart_that_cannot_confirm_the_closed_terminal_names_the_stop() {
    let mut t = world("slopmeister-closed");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    // Orca closes the terminal and then answers no more.
    t.env.insert("TEST_ORCA_CLOSED_FAIL", "1".into());
    let repo = path(&t.repo).to_owned();
    let push = ["--redispatch", "--push-branch", &repo, "feature"];
    let args = [&TOOL[..], &push].concat();
    let failed = t.launch(&args);
    let error = failed["error"].as_str().unwrap_or_default();
    for part in [
        "previous worker stopped, no terminal started",
        "retry: ikarus launch",
        &push.join(" ")[13..],
        "--redispatch",
    ] {
        assert!(error.contains(part), "{part} {failed}");
    }
    assert!(text(t.state.join("calls")).ends_with("terminal close\nterminal list\n"));
    assert!(!t.state.join("live").exists());
    t.env.remove("TEST_ORCA_CLOSED_FAIL");
    let again = t.launch(&args);
    assert_eq!(again["ok"], true, "{again}");
    let state = t.config(&t.ws).join("state.json");
    assert_eq!(read(&state)["ship_target"]["push"], "feature");
    // A confirmation changes nothing, so it refuses another shipping branch before it writes.
    let before = text(&state);
    let refused = t.launch(&["--confirm", "--push-branch", &repo, "other"]);
    let error = refused["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("--confirm only reads the receipt"),
        "{refused}"
    );
    assert_eq!(text(&state), before);
}

#[test]
fn a_failed_change_of_the_client_names_a_command_that_works() {
    let mut t = world("slopmeister-client");
    private_dir(&t.root.join("claude/projects"));
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    t.env.insert("TEST_ORCA_CLOSED_FAIL", "1".into());
    let change = ["--redispatch", "--repin", "--tool", "claude"];
    let roles = [
        "--model",
        "claude-opus-5-6",
        "--set",
        "support.tool=codex",
        "--set",
        "end_reviewer.tool=claude",
    ];
    let failed = t.launch(&[&change[..], &roles].concat());
    let error = failed["error"].as_str().unwrap_or_default();
    assert!(error.contains("previous worker stopped"), "{failed}");
    // The worker is still pinned to Codex.
    assert!(!error.contains("--tool"), "{failed}");
    t.env.remove("TEST_ORCA_CLOSED_FAIL");
    let again = t.launch(&["--redispatch"]);
    assert_eq!(again["ok"], true, "{again}");
}

/// A re-pin replaces the lock and then the state. A stop between them leaves both of them different.
#[test]
fn a_stopped_repin_goes_on_with_a_restart() {
    let (plain, launch) = folder("slopmeister-repin");
    let launch: Vec<_> = launch.iter().map(String::as_str).collect();
    plain.ok(&plain.home, &launch);
    finish_repin(&plain, &launch, &[plain.ws.join(".slopmeister-config")]);

    let t = world("slopmeister-repins");
    let second = t.target("companion");
    let first = t.launch(&[&TOOL[..], &["--repository", path(&second)]].concat());
    assert_eq!(first["ok"], true, "{first}");
    let name = t.ws.file_name().unwrap().to_str().unwrap();
    let launch = ["launch", path(&t.repo), "slopmeister", name];
    let launch = [&launch[..], &["--confirm-timeout", "3"], &TOOL[..]].concat();
    let members = [t.ws.clone(), t.ws.join(".slopmeister-repos/companion")];
    let members = members.map(|ws| t.config(&ws));

    // An error at the companion takes the finished workspace back.
    let files = || {
        members
            .each_ref()
            .map(|dir| ["state.json", "spine.lock.toml"].map(|f| text(dir.join(f))))
    };
    let (old, mode) = (files(), |n| fs::Permissions::from_mode(n));
    put(members[1].join("spine.guard"), "");
    fs::set_permissions(&members[1], mode(0o500)).unwrap();
    let repin = ["--redispatch", "--repin", "--set", "security=high"];
    t.error(
        &t.home,
        &[&launch[..], &repin].concat(),
        "cannot save the pinned profile",
    );
    fs::set_permissions(&members[1], mode(0o700)).unwrap();
    assert_eq!(files(), old);
    finish_repin(&t, &launch, &members);
}

fn finish_repin(t: &World, launch: &[&str], members: &[PathBuf]) {
    let restart = [launch, &["--redispatch"]].concat();
    let repin = [&restart[..], &["--repin", "--set", "security=high"]].concat();
    let files = |dir: &PathBuf| ["state.json", "spine.lock.toml"].map(|f| dir.join(f));
    let copy = || members.iter().map(|dir| files(dir).map(text)).collect();
    let old: Vec<[String; 2]> = copy();
    t.ok(&t.home, &repin);
    let new: Vec<[String; 2]> = copy();
    let stop = |at: usize, lock: &str, kept: &str| {
        for (n, dir) in members.iter().enumerate() {
            let [state, pinned] = files(dir);
            let [row, own] = if n < at { &new[n] } else { &old[n] };
            put(&state, row);
            put(&pinned, own);
            if n == at {
                let mut row = read(&state);
                let next = sha256(&new[n][1]);
                row["spine_lock"] = json!({"text":kept,"next":next});
                put(&state, row.to_string());
                put(&pinned, lock);
            }
        }
    };
    // An earlier release finishes the re-pin and keeps the key, so only the lock counts.
    let mut row = read(&files(&members[0])[0]);
    row["spine_lock"] = json!({"text":&old[0][1],"next":sha256(&new[0][1])});
    put(&files(&members[0])[0], row.to_string());
    t.ok(&t.home, &restart);
    assert_eq!(text(&files(&members[0])[1]), new[0][1]);
    assert!(!text(&files(&members[0])[0]).contains("spine_lock"));
    for at in 0..members.len() {
        // Only the text that the state names comes back, and only over the lock of the re-pin.
        for (lock, kept) in [("edited", &*old[at][1]), (&*new[at][1], "other")] {
            stop(at, lock, kept);
            let refused = "invalid task or profile digest";
            t.error(&t.home, &restart, refused);
            assert_eq!(text(members[at].join("spine.lock.toml")), lock);
        }
        for lock in [&new[at][1], &old[at][1]] {
            for command in [&restart, &repin] {
                stop(at, lock, &old[at][1]);
                if lock == &new[at][1] {
                    let remove = ["workspace", "remove", path(&t.ws), "--force"];
                    t.error(&t.home, &remove, "--redispatch");
                }
                t.ok(&t.home, command);
                let want = if command == &repin || at > 0 {
                    &new
                } else {
                    &old
                };
                let last = if command == &repin { &new } else { &old };
                for (n, dir) in members.iter().enumerate() {
                    let [state, pinned] = files(dir).map(text);
                    assert_eq!(&pinned, if n < at { &want[n][1] } else { &last[n][1] });
                    assert!(state.contains(&sha256(&pinned)) && !state.contains("spine_lock"));
                }
            }
        }
    }
}

#[test]
fn a_restart_names_the_agent_that_still_runs() {
    let mut t = world("slopmeister-occupied");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    let args = [&TOOL[..], &["--redispatch"]].concat();
    // Nobody knows whether the worker stopped, so no text says so.
    t.env.insert("TEST_ORCA_KEPT", "1".into());
    let kept = t.launch(&args);
    let error = kept["error"].as_str().unwrap_or_default();
    assert_eq!(error, "unconfirmed terminal stop");
    t.env.remove("TEST_ORCA_KEPT");
    t.env.insert("TEST_AGENT_LEFT", "1".into());
    let begin = std::time::Instant::now();
    let failed = t.launch(&args);
    let error = failed["error"].as_str().unwrap_or_default();
    for part in ["closure not confirmed", "previous worker stopped", "retry:"] {
        assert!(error.contains(part), "{part} {failed}");
    }
    assert!(begin.elapsed().as_secs() >= 9);
    let failed = t.launch(&args);
    let error = failed["error"].as_str().unwrap_or_default();
    let step = format!("ikarus workspace occupants {}", path(&t.ws));
    assert!(error.contains(&step), "{failed}");
    assert!(!error.contains("worker stopped"), "{failed}");
    t.env.remove("TEST_AGENT_LEFT");
    let again = t.launch(&args);
    assert_eq!(again["ok"], true, "{again}");
}

#[test]
fn a_launch_repeated_after_an_update_keeps_the_hook_trust() {
    let fail = "TEST_ORCA_ADD_FAIL";
    let (mut t, args) = folder("slopmeister-trust");
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    t.env.insert(fail, "1".into());
    t.error(&t.home, &args, "no terminal started");
    t.env.remove(fail);
    next(&t, "next");
    t.ok(&t.home, &args);

    // The state of another workspace moves no trust.
    for foreign in [false, true] {
        let mut t = world("slopmeister-trusted");
        t.env.insert(fail, "1".into());
        let failed = t.launch(&TOOL);
        assert_eq!(failed["ok"], false, "{failed}");
        t.env.remove(fail);
        next(&t, "next");
        if foreign {
            let state = t.config(&t.ws).join("state.json");
            let mut row = read(&state);
            row["worktree"] = json!(t.repo);
            put(&state, row.to_string());
        }
        let again = t.launch(&TOOL);
        assert_eq!(again["ok"], !foreign, "{again}");
        assert_eq!(
            again.to_string().contains("conflicting Codex hook trust"),
            foreign,
            "{again}"
        );
    }
}

/// The repeat stops too, after it deleted the state of the first launch.
#[test]
fn a_launch_stopped_twice_after_an_update_keeps_the_hook_trust() {
    let fail = "TEST_ORCA_ADD_FAIL";
    let mut t = world("slopmeister-twice");
    t.env.insert(fail, "1".into());
    assert_eq!(t.launch(&TOOL)["ok"], false);
    t.env.remove(fail);
    next(&t, "next");
    let real = t.cmd(&t.home, "sh").args(["-c", "command -v git"]).output();
    let real = String::from_utf8(real.unwrap().stdout).unwrap();
    let git = format!(
        "#!/bin/sh\ncase \"$*\" in *\"worktree add\"*) kill -9 $PPID; exit 1;; esac\nexec {} \"$@\"\n",
        real.trim()
    );
    executable(t.tools.join("git"), git);
    let name = t.ws.file_name().unwrap().to_str().unwrap();
    let args = ["launch", path(&t.repo), "slopmeister", name];
    let mut cmd = t.cmd(&t.home, SLOP);
    let killed = run_with_input(cmd.args(args).args(TOOL), t.kickoff);
    assert_eq!(killed.status.code(), None, "{killed:?}");
    assert!(!t.ws.exists());
    fs::remove_file(t.tools.join("git")).unwrap();
    // Another update comes before the third try.
    next(&t, "newer");
    let again = t.launch(&TOOL);
    assert_eq!(again["ok"], true, "{again}");

    let (mut t, args) = folder("slopmeister-double");
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let store = t.root.join("codex/config.toml");
    t.env.insert(fail, "1".into());
    t.error(&t.home, &args, "no terminal started");
    let trusted = text(&store);
    next(&t, "next");
    // The second launch stops after it deleted the old state, so Codex still trusts the first hook.
    let known = references(&t).remove(0);
    let mut row = read(&known);
    row["release"] = read(t.ws.join(".slopmeister-config/state.json"))["release"].clone();
    row["hooks"] = json!([row["release"]]);
    put(&known, row.to_string());
    fs::remove_dir_all(&t.ws).unwrap();
    private_dir(&t.ws);
    put(t.ws.join("slopmeister-double-NOTES.md"), "");
    let failed = t.error(&t.home, &args, "no terminal started");
    assert!(
        !failed["error"].as_str().unwrap().contains("trust"),
        "{failed}"
    );
    assert_ne!(text(&store), trusted);
    // The state has the hooks now, and the new reference names no release, also after an older program.
    let row = read(&references(&t)[0]);
    let keys: Vec<_> = row.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["dev", "ino", "version", "workspace"]);
    // That launch saved its state and can stop before the trust moves. A new workspace at this path
    // gets no trust from the old one.
    put(&store, trusted);
    next(&t, "newer");
    fs::remove_dir_all(&t.ws).unwrap();
    t.error(&t.home, &args, "conflicting Codex hook trust");
}

fn folder(name: &str) -> (World, Vec<String>) {
    let mut t = world(name);
    t.ws = t.root.join("sessions").join(name);
    t.env.insert("TEST_WS", path(&t.ws).into());
    let args = ["launch", "slopmeister", name, "--directory"];
    let args = [&args[..], &["--confirm-timeout", "3"], &TOOL[..]].concat();
    (t, args.into_iter().map(String::from).collect())
}

#[test]
fn a_failed_folder_launch_finishes_with_the_same_command() {
    let (t, args) = folder("slopmeister-folder");
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let refs = t.home.join(".local/state/slop/launch-refs");
    private_dir(&refs);
    fs::set_permissions(&refs, fs::Permissions::from_mode(0o755)).unwrap();
    t.error(&t.home, &args, "unsafe state directory");
    assert!(t.ws.is_dir());
    fs::set_permissions(&refs, fs::Permissions::from_mode(0o700)).unwrap();
    t.ok(&t.home, &args);
    // A terminal exists now, so only a restart may touch the folder.
    t.error(&t.home, &args, "--redispatch");
    // Everything was written, but no worker started.
    let unstart = || {
        let _ = fs::remove_file(t.state.join("live"));
        fs::remove_file(t.ws.join(".slopmeister-config/pending.json")).unwrap();
        fs::remove_dir_all(t.home.join(".local/state/slop/launch")).unwrap();
        for ext in ["orca", "command", "md", "tier", "run"] {
            let _ = fs::remove_file(t.state.join(format!("slopmeister-folder.{ext}")));
        }
    };
    unstart();
    put(t.ws.join("AGENTS.md"), "work");
    t.error(&t.home, &args, "AGENTS.md");
    assert_eq!(text(t.ws.join("AGENTS.md")), "work");
    // The launch stopped while it wrote its files.
    fs::remove_file(t.ws.join("AGENTS.md")).unwrap();
    put(t.ws.join(".slopmeister-tmp/.tmpAbC123"), "half");
    put(t.ws.join(".slopmeister-config/.tmpAbC123"), "half");
    // Another spelling of the path is still this folder.
    let state = t.ws.join(".slopmeister-config/state.json");
    let mut row = read(&state);
    row["worktree"] = json!(path(&t.ws).replace("/sessions/", "//sessions/"));
    put(&state, row.to_string());
    t.ok(&t.home, &args);
    assert!(t.ws.join("AGENTS.md").is_file());
    // The same release is no earlier one.
    assert!(read(&state)["previous"].is_null());
    assert_eq!(references(&t).len(), 1);
    // The launch stopped between its settings and its state.
    unstart();
    let lock = t.ws.join(".slopmeister-config/spine.lock.toml");
    let settings = text(&lock);
    fs::remove_dir_all(&t.ws).unwrap();
    private_dir(&t.ws);
    private_dir(&t.ws.join(".slopmeister-config"));
    put(t.ws.join("slopmeister-folder-NOTES.md"), "");
    put(lock, settings);
    t.ok(&t.home, &args);
}

#[test]
fn a_failed_folder_launch_keeps_every_other_file() {
    let (t, args) = folder("slopmeister-mine");
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let refs = t.home.join(".local/state/slop/launch-refs");
    private_dir(&refs);
    fs::set_permissions(&refs, fs::Permissions::from_mode(0o755)).unwrap();
    t.error(&t.home, &args, "unsafe state directory");
    fs::set_permissions(&refs, fs::Permissions::from_mode(0o700)).unwrap();
    // Work is a file, a filled notes file, a file beside the launcher's own, a folder or a link.
    let notes = "slopmeister-mine-NOTES.md";
    for file in [
        "mine.txt",
        notes,
        ".slopmeister-config/mine",
        ".slopmeister-config/spine.lock.toml",
        ".slopmeister-tmp/mine",
    ] {
        let file = t.ws.join(file);
        put(&file, "work");
        let name = file.file_name().unwrap().to_str().unwrap();
        t.error(&t.home, &args, name);
        assert_eq!(text(&file), "work");
        assert!(t.ws.join(notes).is_file());
        fs::remove_file(&file).unwrap();
        put(t.ws.join(notes), "");
    }
    fs::create_dir(t.ws.join("empty")).unwrap();
    t.error(&t.home, &args, "empty");
    fs::remove_dir(t.ws.join("empty")).unwrap();
    symlink(&t.repo, t.ws.join("link")).unwrap();
    t.error(&t.home, &args, "link");
    assert!(t.ws.join("link").is_symlink());
    fs::remove_file(t.ws.join("link")).unwrap();
    // Without the notes file nothing shows that a launch made the folder.
    fs::remove_file(t.ws.join(notes)).unwrap();
    t.error(&t.home, &args, "workspace exists");
    put(t.ws.join(notes), "");
    // The state of another workspace says nothing about the files here.
    let mine = t.ws.join("mine.txt");
    put(&mine, "work");
    let state = t.ws.join(".slopmeister-config/state.json");
    let row = json!({"worktree":t.repo,"files":{"mine.txt":[sha256("work"), 0o644]}});
    put(&state, row.to_string());
    t.error(&t.home, &args, "state.json");
    assert_eq!(text(&mine), "work");
    fs::remove_file(mine).unwrap();
    // The state names the settings of the launch, so edited ones are work.
    put(
        &state,
        json!({"worktree":t.ws,"spine_digest":sha256("saved")}).to_string(),
    );
    let lock = t.ws.join(".slopmeister-config/spine.lock.toml");
    put(&lock, "work");
    t.error(&t.home, &args, "spine.lock.toml");
    assert_eq!(text(&lock), "work");
    fs::remove_file(lock).unwrap();
    fs::remove_file(state).unwrap();
    t.ok(&t.home, &args);
}

#[test]
fn an_unowned_terminal_is_named_with_the_way_out() {
    let t = world("slopmeister-unowned");
    let first = t.launch(&TOOL);
    assert_eq!(first["ok"], true, "{first}");
    let pending = t.config(&t.ws).join("pending.json");
    let change = |key: &str, value: Value| {
        let mut row = read(&pending);
        row[key] = value;
        put(&pending, row.to_string());
    };
    // A stopped change of the client left the record of the old one, or the launch stopped between
    // the saved handle and this record. Only a restart goes on.
    for (key, value) in [("tool", json!("claude")), ("terminal", Value::Null)] {
        let saved = text(&pending);
        change(key, value);
        let refused = t.launch(&["--confirm"]);
        let error = refused["error"].as_str().unwrap();
        assert!(error.contains("pending launch mismatch"), "{error}");
        assert!(error.contains("--redispatch"), "{error}");
        put(&pending, saved);
    }
    // The launch stopped between the new terminal and its saved handle.
    let record = t.state.join("slopmeister-unowned.orca");
    let handle = text(&record).trim().to_owned();
    fs::remove_file(record).unwrap();
    change("terminal", Value::Null);
    let args = [&TOOL[..], &["--redispatch"]].concat();
    let failed = t.launch(&args);
    let named = format!(
        "unowned terminal {handle} \"worker\" in workspace. Look at it, close it in Orca, then repeat this command"
    );
    assert!(
        failed["error"].as_str().unwrap().contains(&named),
        "{failed}"
    );
    // The launcher closes no terminal that it does not own.
    let live = t.state.join("live");
    assert!(live.exists());
    fs::remove_file(&live).unwrap();
    let again = t.launch(&args);
    assert_eq!(again["ok"], true, "{again}");
    // A person closed the terminal that the launch waits for, so only a restart goes on.
    fs::remove_file(live).unwrap();
    change("tool", json!("claude"));
    let confirm = t.launch(&["--confirm"]);
    let error = confirm["error"].as_str().unwrap();
    assert!(error.contains("has no open terminal"), "{error}");
    assert!(error.contains("--redispatch"), "{error}");
    let again = t.launch(&args);
    assert_eq!(again["ok"], true, "{again}");
}

fn enter(t: &mut World, repo: &Path) {
    let name = t.ws.file_name().unwrap().to_owned();
    t.repo = repo.to_owned();
    t.ws = repo.join(".worktrees").join(name);
    t.env.insert("TEST_WS", path(&t.ws).into());
}
/// The launcher files, which carry only the task name.
fn files(t: &World) -> [String; 4] {
    let name = t.ws.file_name().unwrap().to_str().unwrap();
    ["command", "md", "orca", "run"].map(|ext| text(t.state.join(format!("{name}.{ext}"))))
}
fn refused(reply: &Value, owner: &Path) {
    let error = reply["error"].as_str().unwrap_or_default();
    assert!(
        reply["ok"] == false && error.contains(path(owner)) && error.contains("another name"),
        "{reply}"
    );
}

#[test]
fn a_task_name_serves_one_workspace_at_a_time() {
    let name = "slopmeister-name";
    let mut t = world(name);
    let (first, second) = (t.repo.clone(), t.target("second"));
    let owner = t.ws.clone();
    let launched = t.launch(&TOOL);
    assert_eq!(launched["ok"], true, "{launched}");
    fs::remove_file(t.state.join("live")).unwrap();
    let saved = files(&t);
    // A damaged record names no workspace, so it stops no launch and hides no other record.
    let damaged = format!("{}.1.1.json", "0".repeat(64));
    let known = references(&t).remove(0);
    put(known.with_file_name(damaged), "{");
    // The folder of a companion has the name of its repository, so it holds no task name.
    let companion = t.root.join("other/.slopmeister-repos").join(name);
    private_dir(&companion);
    let mut row = read(&known);
    row["workspace"] = json!(companion);
    put(
        known.with_file_name(format!("{}.1.1.json", "1".repeat(64))),
        row.to_string(),
    );

    enter(&mut t, &second);
    refused(&t.launch(&TOOL), &owner);
    refused(&t.launch(&[&TOOL[..], &["--preflight"]].concat()), &owner);
    assert!(!t.ws.exists());
    assert!(t.git(&second, &["branch", "--list", name]).is_empty());
    let directory = ["launch", "slopmeister", name, "--directory"];
    refused(&t.reply(&t.home, &[&directory[..], &TOOL].concat()), &owner);
    assert!(!t.root.join("sessions").join(name).exists());
    assert_eq!(files(&t), saved);

    enter(&mut t, &first);
    let restart = [&TOOL[..], &["--redispatch"]].concat();
    let again = t.launch(&restart);
    assert_eq!(again["ok"], true, "{again}");
    assert!(files(&t)[0].contains(path(&owner)));
    fs::remove_file(t.state.join("live")).unwrap();

    // The name is free after a removal, and also when somebody deleted the folder by hand.
    t.ok(&t.home, &["workspace", "remove", path(&owner)]);
    put(t.state.join(format!("{name}.run")), "run_first\n");
    enter(&mut t, &second);
    // The first start fails before its terminal, so only the printed retry follows.
    t.env.insert("TEST_ORCA_ADD_FAIL", "1".into());
    let failed = t.launch(&TOOL);
    let error = failed["error"].as_str().unwrap_or_default();
    assert!(error.contains("--redispatch"), "{failed}");
    t.env.remove("TEST_ORCA_ADD_FAIL");
    let next = t.launch(&restart);
    assert_eq!(next["ok"], true, "{next}");
    let [command, _, _, run] = files(&t);
    assert!(command.contains(path(&t.ws)));
    assert_eq!(run, "run_fixture\n");
    fs::remove_file(t.state.join("live")).unwrap();
    fs::remove_dir_all(&t.ws).unwrap();
    enter(&mut t, &first);
    t.git(&first, &["branch", "-D", name]);
    let last = t.launch(&TOOL);
    assert_eq!(last["ok"], true, "{last}");
}

#[test]
fn a_name_that_an_older_program_shared_restarts_only_its_owner() {
    let mut t = world("slopmeister-twins");
    let (first, second) = (t.repo.clone(), t.target("second"));
    let launched = t.launch(&TOOL);
    assert_eq!(launched["ok"], true, "{launched}");
    fs::remove_file(t.state.join("live")).unwrap();
    // The peer gives every terminal the same handle.
    let pending = t.config(&t.ws).join("pending.json");
    let mut row = read(&pending);
    row["terminal"] = json!("term_first");
    put(&pending, row.to_string());

    enter(&mut t, &second);
    let owner = t.ws.clone();
    let launched = unseen(&t.home, || t.launch(&TOOL));
    assert_eq!(launched["ok"], true, "{launched}");
    fs::remove_file(t.state.join("live")).unwrap();
    let saved = files(&t);
    let restart = [&TOOL[..], &["--redispatch"]].concat();
    enter(&mut t, &first);
    refused(&t.launch(&restart), &owner);
    assert_eq!(files(&t), saved);
    assert_eq!(read(&pending), row);

    enter(&mut t, &second);
    let again = t.launch(&restart);
    assert_eq!(again["ok"], true, "{again}");
    assert!(files(&t)[0].contains(path(&owner)));
    fs::remove_file(t.state.join("live")).unwrap();
    let [_, _, orca, _] = files(&t);
    t.ok(&t.home, &["workspace", "remove", path(&owner)]);

    // An older program left these files. The inbox of the removed workspace stays with it.
    put(t.state.join("slopmeister-twins.run"), "run_second\n");
    put(t.state.join("slopmeister-twins.orca"), orca);
    enter(&mut t, &first);
    let last = t.launch(&restart);
    assert_eq!(last["ok"], true, "{last}");
    let [command, _, _, run] = files(&t);
    assert!(command.contains(path(&t.ws)));
    assert_eq!(run, "run_fixture\n");
}

/// Every path below a folder with its content, so that any change to it shows.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut stack = vec![root.to_owned()];
    while let Some(path) = stack.pop() {
        let meta = path.symlink_metadata().unwrap();
        let content = if meta.is_dir() {
            stack.extend(path.read_dir().unwrap().map(|e| e.unwrap().path()));
            vec![]
        } else if meta.is_symlink() {
            fs::read_link(&path)
                .unwrap()
                .into_os_string()
                .into_encoded_bytes()
        } else {
            fs::read(&path).unwrap()
        };
        found.insert(path, content);
    }
    found
}

/// Names each path that is gone, new or changed between two snapshots.
fn difference(before: &BTreeMap<PathBuf, Vec<u8>>, after: &BTreeMap<PathBuf, Vec<u8>>) -> String {
    let mut found = String::new();
    for path in before
        .keys()
        .chain(after.keys().filter(|p| !before.contains_key(*p)))
    {
        let how = match (before.get(path), after.get(path)) {
            (old, new) if old == new => continue,
            (_, None) => "gone",
            (None, _) => "new",
            _ => "changed",
        };
        found.push_str(&format!("{how}: {}\n", path.display()));
    }
    found
}

fn launch_files(t: &World, name: &str) -> Vec<PathBuf> {
    let names = ["md", "command", "orca", "run", "tier"];
    names.map(|e| t.state.join(format!("{name}.{e}"))).into()
}

#[test]
fn removal_takes_nothing_from_a_running_neighbour() {
    let mut t = world("slopmeister-finished");
    assert_eq!(t.launch(&TOOL)["ok"], true);
    fs::remove_file(t.state.join("live")).unwrap();
    let finished = t.ws.clone();
    // The second session starts later and is still running while the first one goes.
    t.ws = t.repo.join(".worktrees/slopmeister-running");
    t.env.insert("TEST_WS", path(&t.ws).into());
    assert_eq!(t.launch(&TOOL)["ok"], true);
    assert!(t.state.join("live").exists());
    for ws in [&finished, &t.ws] {
        let clone = ws.join(".slopmeister-tmp/claude/scratchpad/clone");
        t.git(&t.repo, &["clone", "-q", path(&t.repo), path(&clone)]);
        put(ws.join(".slopmeister-tmp/.tmpread/result"), "a result");
        let name = ws.file_name().unwrap().to_str().unwrap();
        // Claude on macOS keeps its scratch outside the workspace without its own variable.
        let command = text(t.state.join(format!("{name}.command")));
        for key in ["TMPDIR", "CLAUDE_CODE_TMPDIR"] {
            let set = format!(" {key}={} ", path(&ws.join(".slopmeister-tmp")));
            assert!(command.contains(&set), "{command}");
        }
        for file in launch_files(&t, name).iter().filter(|f| !f.exists()) {
            put(file, "{}");
        }
    }
    let running = t.ws.join(".slopmeister-tmp/claude/scratchpad/clone");
    // Since version 2.55 Git removes the lock of its upkeep in the background after a commit has
    // returned. In the foreground nothing changes this clone after the first look.
    let wait = ["-c", "gc.autoDetach=false"];
    let commit = ["commit", "-q", "--allow-empty", "-m", "only here"];
    t.git(&running, &[&wait[..], &commit].concat());
    put(running.join("unsaved"), "work");
    put(t.ws.join("unsaved"), "work");
    let gate = slop_spine::receipt::gate_root(&t.home, "slopmeister-running").unwrap();
    fs::create_dir_all(gate.join(".run-live/copy")).unwrap();
    let meta = t.repo.join(".git/worktrees/slopmeister-running");
    let kept = || {
        let files = launch_files(&t, "slopmeister-running");
        let roots = [t.ws.clone(), gate.clone(), meta.clone()];
        roots
            .iter()
            .chain(&files)
            .flat_map(|p| snapshot(p))
            .collect::<BTreeMap<_, _>>()
    };
    let before = kept();

    let removed = t.ok(&t.home, &["workspace", "remove", path(&finished)]);
    assert_eq!(removed["removed"], true, "{removed}");
    assert!(!finished.exists());
    assert_eq!(difference(&before, &kept()), "", "in the running session");
    let reference = |ws: &Path| {
        let rows = references(&t);
        rows.iter().any(|r| read(r)["workspace"] == json!(ws))
    };
    assert!(reference(&t.ws) && !reference(&finished));
    let left: Vec<_> = launch_files(&t, "slopmeister-finished")
        .into_iter()
        .filter(|f| f.exists())
        .collect();
    // The tier record is the only one that a later look at the branch needs.
    assert_eq!(left, [t.state.join("slopmeister-finished.tier")]);
    // The running session itself cannot be removed.
    t.error(
        &t.home,
        &["workspace", "remove", path(&t.ws), "--force"],
        "occupied",
    );
    assert_eq!(difference(&before, &kept()), "", "in the running session");
}

#[test]
fn a_namesake_keeps_the_launch_files() {
    let name = "slopmeister-same";
    let t = world(name);
    assert_eq!(t.launch(&TOOL)["ok"], true);
    fs::remove_file(t.state.join("live")).unwrap();
    // A later launch of the same name in another repository wrote these files.
    let command = t.state.join(format!("{name}.command"));
    let other = text(&command).replace(path(&t.repo), "/another/repository");
    put(&command, &other);
    t.ok(&t.home, &["workspace", "remove", path(&t.ws)]);
    assert_eq!(text(&command), other);
    assert!(t.state.join(format!("{name}.md")).exists());
}

#[test]
fn a_scratch_repository_goes_only_when_nothing_is_lost() {
    let t = world("slopmeister-scratch");
    put(t.repo.join("file"), "one");
    t.git(&t.repo, &["add", "file"]);
    t.git(&t.repo, &["commit", "-qm", "two"]);
    assert_eq!(t.launch(&TOOL)["ok"], true);
    fs::remove_file(t.state.join("live")).unwrap();
    let scratch = t.ws.join(".slopmeister-tmp");
    let clone = |name: &str, args: &[&str]| {
        let dir = scratch.join("deep").join(name);
        t.git(&t.repo, &[&["clone", "-q"], args, &[path(&dir)]].concat());
        dir
    };
    let commit = |dir: &Path| {
        t.git(dir, &["commit", "-q", "--allow-empty", "-m", "only here"]);
        t.git(dir, &["rev-parse", "HEAD"])
    };
    let remove = ["workspace", "remove", path(&t.ws), "--force"];
    let refuses = |dir: &Path, why: &str| {
        let reply = t.error(
            &t.home,
            &remove,
            "nested checkout must be removed separately",
        );
        let error = reply["error"].as_str().unwrap();
        assert!(error.contains(path(dir)) && error.contains(why), "{error}");
        assert!(t.ws.join("file").exists() && dir.exists());
        fs::remove_dir_all(dir).unwrap();
    };

    let repo = path(&t.repo);
    let file = format!("file://{repo}");
    // A commit on a branch, on a detached HEAD, in a stash and in a linked worktree.
    let dir = clone("branch", &[repo]);
    refuses(&dir, &commit(&dir));
    let dir = clone("detached", &[repo]);
    t.git(&dir, &["checkout", "-q", "--detach"]);
    refuses(&dir, &commit(&dir));
    let dir = clone("stash", &[repo]);
    put(dir.join("file"), "changed");
    t.git(&dir, &["stash", "-q"]);
    refuses(&dir, &t.git(&dir, &["rev-parse", "refs/stash"]));
    let dir = clone("unsaved", &[repo]);
    put(dir.join("new"), "work");
    refuses(&dir, "uncommitted");
    // So can a flag on a file.
    let dir = clone("flagged", &[repo]);
    let name = t
        .git(&dir, &["ls-files"])
        .lines()
        .next()
        .unwrap()
        .to_owned();
    t.git(&dir, &["update-index", "--assume-unchanged", &name]);
    put(dir.join(&name), "work");
    refuses(&dir, "hides");
    // The settings of a clone can hide new files from a plain status.
    let dir = clone("quiet", &[repo]);
    t.git(&dir, &["config", "status.showUntrackedFiles", "no"]);
    put(dir.join("new"), "work");
    refuses(&dir, "uncommitted");
    // Without its remote a clone still shares the first commit with the project.
    let dir = clone("no-remote", &[repo]);
    t.git(&dir, &["remote", "remove", "origin"]);
    refuses(&dir, &commit(&dir));
    let dir = clone("single", &["--single-branch", "--branch", "main", &file]);
    t.git(&dir, &["remote", "remove", "origin"]);
    refuses(&dir, &commit(&dir));
    let bundle = t.root.join("project.bundle");
    t.git(&t.repo, &["bundle", "create", "-q", path(&bundle), "main"]);
    let dir = clone("bundle", &["--branch", "main", path(&bundle)]);
    t.git(&dir, &["remote", "remove", "origin"]);
    refuses(&dir, &commit(&dir));
    // The oldest commit of a shallow clone is not the first one of the project.
    let dir = clone("shallow", &["--depth", "1", &file]);
    t.git(&dir, &["remote", "remove", "origin"]);
    refuses(&dir, "shallow");
    // A remote in the same scratch folder goes too, so it saves nothing.
    let bare = scratch.join("bare.git");
    t.git(&t.repo, &["clone", "-q", "--bare", repo, path(&bare)]);
    let dir = clone("pushed", &[path(&bare)]);
    let id = commit(&dir);
    t.git(&dir, &["push", "-q", "origin", "HEAD"]);
    refuses(&dir, &id);
    // Git reads the workspace itself when the inner Git folder is damaged.
    let dir = scratch.join("deep/damaged");
    fs::create_dir_all(dir.join(".git")).unwrap();
    refuses(&dir, "Git cannot read it");
    let dir = clone("lost-object", &[repo]);
    put(
        dir.join(".git/refs/heads/lost"),
        format!("{}\n", "1".repeat(40)),
    );
    refuses(&dir, "Git cannot read it");
    let dir = scratch.join("deep/link");
    fs::create_dir_all(&dir).unwrap();
    symlink(t.repo.join(".git"), dir.join(".git")).unwrap();
    refuses(&dir, "");
    // An unpacked archive can bring its own settings. Its program never runs.
    let dir = clone("filter", &[repo]);
    let ran = t.root.join("ran");
    let program = format!("touch {}; cat", path(&ran));
    let more = dir.join(".git/more");
    t.git(
        &dir,
        &["config", "-f", path(&more), "filter.own.clean", &program],
    );
    t.git(&dir, &["config", "include.path", path(&more)]);
    put(dir.join(".git/info/attributes"), "* filter=own\n");
    put(dir.join("file"), "two");
    refuses(&dir, "program");
    assert!(!ran.exists());
    // A worktree of a real repository keeps its record there.
    let dir = scratch.join("deep/linked");
    t.git(&t.repo, &["worktree", "add", "-q", "--detach", path(&dir)]);
    refuses(&dir, "outside");
    t.git(&t.repo, &["worktree", "prune"]);
    // A checkout elsewhere keeps its staged files in the repository that made it.
    let elsewhere = t.root.join("elsewhere");
    let own = |dir: &Path| {
        let args = ["worktree", "add", "-q", "--detach", path(&elsewhere)];
        t.git(dir, &args);
        put(elsewhere.join("staged"), "work");
        t.git(&elsewhere, &["add", "staged"]);
    };
    let dir = clone("owner", &[repo]);
    own(&dir);
    refuses(&dir, "checkout elsewhere");
    fs::remove_dir_all(&elsewhere).unwrap();
    // So does one that a test repository made.
    let dir = scratch.join("deep/foreign-owner");
    fs::create_dir_all(&dir).unwrap();
    t.git(&dir, &["init", "-q"]);
    commit(&dir);
    own(&dir);
    refuses(&dir, "checkout elsewhere");
    fs::remove_dir_all(&elsewhere).unwrap();

    // These go: a clean clone, one with a pushed commit, test repositories and a marker file.
    let clean = clone("clean", &[repo]);
    // The record of a deleted checkout holds nothing back.
    own(&clean);
    fs::remove_dir_all(&elsewhere).unwrap();
    let shipped = clone("shipped", &[repo]);
    t.git(
        &shipped,
        &[
            "remote",
            "set-url",
            "origin",
            "https://example.test/project.git",
        ],
    );
    let id = commit(&shipped);
    t.git(&shipped, &["update-ref", "refs/remotes/origin/task", &id]);
    let foreign = scratch.join("deep/foreign");
    let empty = scratch.join("deep/empty");
    for dir in [&foreign, &empty] {
        fs::create_dir_all(dir).unwrap();
        t.git(dir, &["init", "-q"]);
    }
    commit(&foreign);
    put(foreign.join("new"), "fixture");
    let tree = scratch.join("deep/foreign-tree");
    t.git(
        &foreign,
        &["worktree", "add", "-q", "--detach", path(&tree)],
    );
    commit(&tree);
    put(scratch.join("cache/.git"), "");
    let mut goes = [clean, shipped, foreign, empty, tree];
    goes.sort();
    // A `.git` outside the scratch folder still refuses.
    let outside = t.ws.join("outside");
    t.git(&t.repo, &["clone", "-q", repo, path(&outside)]);
    refuses(&outside, "");
    put(outside.join(".git"), "");
    refuses(&outside, "");
    // The output names each repository, also in the result.
    let mut cmd = t.cmd(&t.home, SLOP);
    let out = cmd.arg("--json").args(remove).output().unwrap();
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(
        reply["result"]["scratch_repositories"],
        json!(goes),
        "{reply}"
    );
    let log = String::from_utf8(out.stderr).unwrap();
    for dir in &goes {
        assert!(
            log.contains(&format!("scratch repository goes too: {}\n", path(dir))),
            "{log}"
        );
    }
    assert!(!t.ws.exists());
}

/// Git keeps work in places that neither its references nor `git status` show.
#[test]
fn a_scratch_repository_with_work_out_of_sight_stays() {
    let t = world("slopmeister-sight");
    put(t.repo.join("file"), "one");
    t.git(&t.repo, &["add", "file"]);
    // The project has a submodule that a plain clone leaves empty.
    let head = t.git(&t.repo, &["rev-parse", "HEAD"]);
    let link = format!("160000,{head},module");
    fs::create_dir(t.repo.join("module")).unwrap();
    t.git(
        &t.repo,
        &["update-index", "--add", "--cacheinfo", link.as_str()],
    );
    t.git(&t.repo, &["commit", "-qm", "two"]);
    t.git(&t.repo, &["commit", "-q", "--allow-empty", "-m", "three"]);
    let started = t.launch(&TOOL);
    assert_eq!(started["ok"], true, "{started}");
    fs::remove_file(t.state.join("live")).unwrap();
    let scratch = t.ws.join(".slopmeister-tmp");
    let remove = ["workspace", "remove", path(&t.ws), "--force"];
    let clone = |name: &str| {
        let dir = scratch.join(name);
        t.git(&t.repo, &["clone", "-q", path(&t.repo), path(&dir)]);
        dir
    };
    let commit = |dir: &Path| {
        t.git(dir, &["commit", "-q", "--allow-empty", "-m", "only here"]);
        t.git(dir, &["rev-parse", "HEAD"])
    };
    let refuses = |dir: &Path, why: &str| {
        assert_eq!(t.git(dir, &["status", "--porcelain"]), "");
        let error = t.error(&t.home, &remove, why)["error"].to_string();
        assert!(error.contains(path(dir)), "{error}");
        fs::remove_dir_all(dir).unwrap();
    };

    // An edit that a stopped rebase put aside.
    let dir = clone("rebase");
    put(dir.join("file"), "work");
    let editor = ["config", "sequence.editor", "sed -i.bak s/^pick/edit/"];
    t.git(&dir, &editor);
    t.git(&dir, &["rebase", "-q", "-i", "--autostash", "HEAD~1"]);
    refuses(&dir, "has not finished");
    // The commit where a bisect started, and one that a merge has not taken in yet.
    let dir = clone("bisect");
    t.git(&dir, &["checkout", "-q", "--detach", "HEAD~1"]);
    commit(&dir);
    t.git(&dir, &["bisect", "start", "origin/main", "origin/main~2"]);
    refuses(&dir, "has not finished");
    let dir = clone("merge");
    t.git(&dir, &["checkout", "-q", "--detach"]);
    let id = commit(&dir);
    t.git(&dir, &["checkout", "-q", "main"]);
    t.git(
        &dir,
        &["merge", "-q", "--no-ff", "--no-commit", "-s", "ours", &id],
    );
    refuses(&dir, "has not finished");
    // A file in the empty folder of a submodule, and the repository of one without a checkout.
    let dir = clone("module");
    put(dir.join("module/new"), "work");
    refuses(&dir, "submodules");
    let dir = clone("modules");
    let hidden = dir.join(".git/modules/module");
    t.git(&t.repo, &["clone", "-q", "--bare", ".", path(&hidden)]);
    refuses(&dir, "submodules");
    // Large files have only a pointer in the commit.
    let dir = clone("large");
    put(dir.join(".git/lfs/objects/content"), "work");
    refuses(&dir, "large files");
    let dir = clone("large-elsewhere");
    t.git(&dir, &["config", "lfs.storage", "large"]);
    refuses(&dir, "large files");
    // The project has the newest stash entry, but not the older one.
    let dir = clone("stashes");
    for text in ["older", "newer"] {
        put(dir.join("file"), text);
        t.git(&dir, &["stash", "-q"]);
    }
    let older = t.git(&dir, &["rev-parse", "stash@{1}"]);
    t.git(&t.repo, &["fetch", "-q", path(&dir), "refs/stash"]);
    refuses(&dir, &older);
    // Newer Git can keep the name of a parked edit in a table instead of a file.
    let dir = scratch.join("table");
    let mut cmd = t.cmd(&t.repo, "git");
    cmd.args(["clone", "-q", "--ref-format=reftable", ".", path(&dir)]);
    if cmd.output().unwrap().status.success() {
        t.git(&dir, &["checkout", "-q", "-b", "side", "HEAD~1"]);
        commit(&dir);
        t.git(&t.repo, &["fetch", "-q", path(&dir), "side"]);
        t.git(&dir, &["checkout", "-q", "main"]);
        put(dir.join("file"), "work");
        t.git(&dir, &["merge", "-q", "--squash", "--autostash", "side"]);
        refuses(&dir, "has not finished");
    }
    // A checkout below the Git folder.
    let dir = clone("below");
    let tree = dir.join(".git/tree");
    t.git(&dir, &["worktree", "add", "-q", "--detach", path(&tree)]);
    put(tree.join("new"), "work");
    refuses(&dir, "checkout elsewhere");
    // Settings that place the checkout of a test repository elsewhere.
    let elsewhere = t.root.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let dir = scratch.join("placed");
    fs::create_dir(&dir).unwrap();
    t.git(&dir, &["init", "-q"]);
    commit(&dir);
    t.git(&dir, &["config", "core.worktree", path(&elsewhere)]);
    refuses(&dir, "another work tree");
    // A joined history makes a commit look older than a pushed one, or the project look younger.
    let dir = clone("joined");
    let far = "https://example.test/project.git";
    t.git(&dir, &["remote", "set-url", "origin", far]);
    t.git(&dir, &["checkout", "-q", "--orphan", "old"]);
    let id = commit(&dir);
    t.git(&dir, &["checkout", "-q", "main"]);
    let root = t.git(&t.repo, &["rev-list", "--max-parents=0", "main"]);
    fs::create_dir_all(dir.join(".git/info")).unwrap();
    put(dir.join(".git/info/grafts"), format!("{root} {id}\n"));
    refuses(&dir, &id);
    let dir = clone("younger");
    t.git(&dir, &["remote", "remove", "origin"]);
    let id = commit(&dir);
    let tree = t.git(&t.repo, &["rev-parse", "main^{tree}"]);
    let old = t.git(&t.repo, &["commit-tree", &tree, "-m", "old"]);
    t.git(&t.repo, &["replace", "--graft", &root, &old]);
    refuses(&dir, &id);

    // A plain clone of a project with a submodule goes. A branch can have any name.
    clone("plain");
    let dir = scratch.join("named");
    let mut cmd = t.cmd(&t.repo, "git");
    cmd.args(["clone", "-q", "--ref-format=reftable", ".", path(&dir)]);
    if cmd.output().unwrap().status.success() {
        t.git(&dir, &["branch", "sequencer"]);
    }
    t.ok(&t.home, &remove);
    assert!(!t.ws.exists());
}

/// The scratch repositories have the same check for a stopped operation.
#[test]
fn a_workspace_with_an_unfinished_merge_stays() {
    let t = world("slopmeister-unfinished");
    let started = t.launch(&TOOL);
    assert_eq!(started["ok"], true, "{started}");
    fs::remove_file(t.state.join("live")).unwrap();
    t.git(&t.repo, &["commit", "-q", "--allow-empty", "-m", "two"]);
    let merge = ["merge", "-q", "--no-ff", "--no-commit", "main"];
    t.git(&t.ws, &merge);
    assert_eq!(t.git(&t.ws, &["status", "--porcelain"]), "");
    let remove = ["workspace", "remove", path(&t.ws)];
    t.error(&t.home, &remove, "has not finished");
    assert!(t.ws.exists());

    t.git(&t.ws, &["commit", "-qm", "Take main"]);
    let reply = t.reply(&t.home, &remove);
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!t.ws.exists());
}

/// Git's record of a workspace gets the same check when the folder is gone.
#[test]
fn a_lost_workspace_keeps_the_staged_files_of_its_record() {
    let cases = [
        ("slopmeister-staged", true),
        ("slopmeister-module", true),
        ("slopmeister-merging", false),
    ];
    for (name, staged) in cases {
        let t = world(name);
        let started = t.launch(&TOOL);
        assert_eq!(started["ok"], true, "{started}");
        fs::remove_file(t.state.join("live")).unwrap();
        let why = if staged {
            if name.ends_with("module") {
                // This setting must not hide the staged commit of a submodule.
                t.git(&t.repo, &["config", "diff.ignoreSubmodules", "all"]);
                let entry = format!("160000,{},new", t.git(&t.ws, &["rev-parse", "HEAD"]));
                t.git(&t.ws, &["update-index", "--add", "--cacheinfo", &entry]);
            } else {
                put(t.ws.join("new"), "work");
                t.git(&t.ws, &["add", "new"]);
            }
            "holds staged files: new"
        } else {
            t.git(&t.repo, &["commit", "-q", "--allow-empty", "-m", "two"]);
            t.git(&t.ws, &["merge", "-q", "--no-ff", "--no-commit", "main"]);
            "has not finished"
        };
        let index = t.config(&t.ws).with_file_name("index");
        fs::remove_dir_all(&t.ws).unwrap();
        let remove = ["workspace", "remove", path(&t.ws)];
        t.error(&t.home, &remove, why);
        assert!(index.exists());

        let reply = t.reply(&t.home, &[&remove[..], &["--force"]].concat());
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(!index.exists());
    }
}
