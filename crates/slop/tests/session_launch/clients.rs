use super::*;

/// Launches one slotted worker and ends it. Returns its slot state folder and release arguments.
fn slotted(t: &mut World, name: &str, n: i64) -> (PathBuf, Vec<String>) {
    let slots = t.home.join("slots");
    t.env.insert("SLOT_STATE_DIR", path(&slots).into());
    t.ws = t.repo.join(".worktrees").join(name);
    t.env.insert("TEST_WS", path(&t.ws).into());
    let target = [path(&t.repo), "slopmeister", name].map(String::from);
    let wanted = n.to_string();
    let up = [
        &["slot", "up"][..],
        &target.each_ref().map(String::as_str),
        &["--slot", &wanted, "--tool", "codex"],
        &["--model", "fixture-model", "--confirm-timeout", "3"],
    ]
    .concat();
    // A released ephemeral port can be taken before `slot up` binds it.
    let done = (0..16).any(|_| {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        put(
            t.home
                .join(".config/slop/overlay/plots/slopmeister/plot.toml"),
            PLOT.replace(
                "none = true",
                &format!(
                    "max = 4\n[slots.ports]\nSAMPLE_PORT = {}",
                    i64::from(port) - n
                ),
            ),
        );
        let reply = t.reply(&t.home, &up);
        assert!(
            reply["ok"] == true || reply["error"].as_str().unwrap().contains("unavailable"),
            "{reply}"
        );
        reply["ok"] == true
    });
    assert!(done, "no free port");
    fs::remove_file(t.state.join("live")).unwrap();
    let down = [&["slot".into(), "down".into()][..], &target].concat();
    (slots.join(format!("slopmeister-slot{n}")), down)
}

#[test]
fn slot_release_finishes_a_removal_that_stopped_halfway() {
    let mut t = World::new("slopmeister-half");
    for file in ["kept.txt", "lost.txt"] {
        put(t.repo.join(file), "saved\n");
    }
    t.git(&t.repo, &["add", "."]);
    t.git(&t.repo, &["commit", "-m", "Add files"]);
    let status = |t: &World| {
        let v = t.ok(&t.home, &["slot", "status", path(&t.repo)]);
        v.as_str().unwrap().to_owned()
    };
    let down = |t: &World, args: &[String], extra: &[&str]| {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        t.reply(&t.home, &[&args[..], extra].concat())
    };
    let kept = |t: &World, data: &Path, v: Value, reason: &str| {
        assert!(
            v["ok"] == false && v["error"].as_str().unwrap().contains(reason),
            "{reason}: {v}"
        );
        assert!(data.join(".slot.env").is_file() && t.ws.is_dir(), "{v}");
    };
    let refs = |t: &World| {
        let dir = t.home.join(".local/state/slop/launch-refs");
        let rows = dir.read_dir().unwrap().map(|e| e.unwrap().path());
        rows.filter(|p| p.extension().is_some_and(|e| e == "json"))
            .count()
    };

    // The real case: the slot file, tracked files and launcher files are gone, Git's link is not.
    let (data, args) = slotted(&mut t, "slopmeister-half", 1);
    // A stopped launch leaves the temporary file of a reference behind. It is no reference.
    let known = t.home.join(".local/state/slop/launch-refs");
    put(known.join(".tmpQ7x2Lk"), "");
    let key = sha256(path(&t.ws).as_bytes());
    put(known.join(format!("{key}.tmp")), "");
    for file in [".slot.env", "lost.txt", "AGENTS.md"] {
        fs::remove_file(t.ws.join(file)).unwrap();
    }
    fs::remove_dir_all(t.ws.join(".agents")).unwrap();
    let command = format!("ikarus slot down {} --slot 1", args[2..].join(" "));
    assert!(status(&t).ends_with(&command), "{}", status(&t));
    let taken = t.error(
        &t.home,
        &[
            "slot",
            "up",
            path(&t.repo),
            "slopmeister",
            "slopmeister-next",
            "--slot",
            "1",
            "--tool",
            "codex",
        ],
        &command,
    );
    assert!(
        taken["error"].as_str().unwrap().contains("slot 1"),
        "{taken}"
    );
    kept(&t, &data, down(&t, &args, &[]), &command);
    for action in ["remove", "forget"] {
        let reply = t.reply(&t.home, &["workspace", action, path(&t.ws)]);
        kept(&t, &data, reply, &command);
    }
    kept(&t, &data, down(&t, &args, &["--slot", "2"]), "missing");
    put(t.ws.join("kept.txt"), "changed\n");
    kept(&t, &data, down(&t, &args, &["--slot", "1"]), "unsaved work");
    t.git(&t.ws, &["add", "kept.txt"]);
    kept(&t, &data, down(&t, &args, &["--slot", "1"]), "unsaved work");
    t.git(&t.ws, &["checkout", "HEAD", "--", "kept.txt"]);
    put(t.state.join("live"), "");
    kept(&t, &data, down(&t, &args, &["--slot", "1"]), "occupied");
    fs::remove_file(t.state.join("live")).unwrap();
    let record = text(data.join(".slot.env"));
    for (from, to) in [
        ("SLOT_TARGET=slopmeister", "SLOT_TARGET=other"),
        ("SLOT_NAME=slopmeister-half", "SLOT_NAME=slopmeister-else"),
    ] {
        put(data.join(".slot.env"), record.replace(from, to));
        let reply = down(&t, &args, &["--slot", "1", "--force"]);
        kept(&t, &data, reply, "slot owner mismatch");
    }
    put(data.join(".slot.env"), record);
    let done = down(&t, &args, &["--slot", "1"]);
    assert_eq!(done["result"]["removed"], true, "{done}");
    assert!(!data.exists() && !t.ws.exists());
    assert_eq!(status(&t), "");
    let again = down(&t, &args, &["--slot", "1"]);
    assert_eq!(again["result"]["removed"], false, "{again}");
    assert_eq!(refs(&t), 0);

    // Without Git's link, first with Git's own record of the worktree and then without it.
    for (name, pruned) in [("slopmeister-link", false), ("slopmeister-prune", true)] {
        let (data, args) = slotted(&mut t, name, 2);
        fs::remove_file(t.ws.join(".git")).unwrap();
        fs::remove_file(t.ws.join(".slot.env")).unwrap();
        if pruned {
            t.git(&t.repo, &["worktree", "prune"]);
            // Git can also leave the link behind when its own record is gone.
            put(t.ws.join(".git"), "gitdir: /missing/worktrees/record\n");
        }
        let slot = ["--slot", "2"];
        let force = ["--slot", "2", "--force"];
        // Each message names the command that `force` runs below, and says what can be lost.
        let command = format!(
            "inspect it first, then release with: ikarus {} --slot 2 --force",
            args.join(" ")
        );
        assert!(status(&t).ends_with(&command), "{}", status(&t));
        kept(&t, &data, down(&t, &args, &[]), &command);
        for action in ["remove", "forget"] {
            let reply = t.reply(&t.home, &["workspace", action, path(&t.ws)]);
            kept(&t, &data, reply, &command);
        }
        let reply = down(&t, &args, &slot);
        kept(
            &t,
            &data,
            reply.clone(),
            "nobody can tell whether unsaved work is lost",
        );
        kept(&t, &data, reply, "--slot 2 --force");
        put(t.state.join("live"), "");
        kept(&t, &data, down(&t, &args, &force), "occupied");
        fs::remove_file(t.state.join("live")).unwrap();
        // The slot record names no repository, so a namesake elsewhere leaves the owner unknown.
        let namesake = known.join(format!("{}.1.1.json", "0".repeat(64)));
        // One such file stops every slot, so the refusal names it and the next step.
        let step = format!("{}. Look at it, then move it away", namesake.display());
        for damaged in ["", "{}"] {
            put(&namesake, damaged);
            kept(&t, &data, down(&t, &args, &force), &step);
        }
        put(
            &namesake,
            json!({"version":1,"workspace":t.root.join("else/.worktrees").join(name)}).to_string(),
        );
        kept(&t, &data, down(&t, &args, &force), "another repository");
        fs::remove_file(namesake).unwrap();
        if !pruned {
            let claim = t
                .repo
                .join(".git/worktrees")
                .join(name)
                .join("slopmeister-config/issue.json");
            put(
                &claim,
                json!({"workspace":t.ws,"phase":"active"}).to_string(),
            );
            kept(&t, &data, down(&t, &args, &force), "issue claim");
            fs::remove_file(claim).unwrap();
        }
        let done = down(&t, &args, &force);
        assert_eq!(done["result"]["removed"], true, "{done}");
        assert!(!data.exists() && !t.ws.exists());
        assert!(!t.git(&t.repo, &["worktree", "list"]).contains(name));
        assert_eq!(status(&t), "");
        let again = down(&t, &args, &force);
        assert_eq!(again["result"]["removed"], false, "{again}");
        assert_eq!(refs(&t), 0);
    }

    // Stopped after the worktree was gone and before the slot was free.
    let (data, args) = slotted(&mut t, "slopmeister-gone", 3);
    t.git(&t.repo, &["worktree", "remove", "--force", path(&t.ws)]);
    assert!(status(&t).ends_with("--slot 3"), "{}", status(&t));
    t.error(&t.home, &["workspace", "forget", path(&t.ws)], "--slot 3");
    put(t.state.join("live"), "");
    let busy = down(&t, &args, &["--slot", "3"]);
    assert!(busy["ok"] == false && data.is_dir(), "{busy}");
    fs::remove_file(t.state.join("live")).unwrap();
    // Another number must not retire the launch reference, the last proof of the owner.
    let wrong = down(&t, &args, &["--slot", "4"]);
    assert!(
        wrong["ok"] == false && wrong["error"].as_str().unwrap().contains("--slot 3"),
        "{wrong}"
    );
    let done = down(&t, &args, &["--slot", "3"]);
    assert_eq!(done["result"]["removed"], true, "{done}");
    assert!(!data.exists());
    assert_eq!(refs(&t), 0);
}

#[test]
fn a_stopped_slot_release_names_the_command_that_finishes_it() {
    let mut t = World::new("slopmeister-stop");
    put(t.repo.join("kept.txt"), "saved\n");
    t.git(&t.repo, &["add", "."]);
    t.git(&t.repo, &["commit", "-m", "Add file"]);
    let repo = t.target("companion");
    let mode =
        |dir: &Path, mode| fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
    // Git stops with its link intact, also after `--force` with an edited file, and without its link.
    for (name, given, needed) in [
        ("slopmeister-stop", &[][..], &[][..]),
        ("slopmeister-edit", &["--force"], &["--force"]),
        ("slopmeister-left", &[], &["--force"]),
    ] {
        let (data, args) = slotted(&mut t, name, 1);
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let parent = t.ws.parent().unwrap().to_owned();
        if name == "slopmeister-left" {
            mode(&parent, 0o500);
        } else {
            let script = "#!/bin/sh\n[ \"$1 $2\" = \"worktree remove\" ] || exec GIT \"$@\"\nrm \"$3/AGENTS.md\"\nexit 1\n";
            let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
                .map(|dir| dir.join("git"))
                .find(|file| file.is_file())
                .unwrap();
            executable(t.tools.join("git"), script.replace("GIT", path(&git)));
        }
        if !given.is_empty() {
            put(t.ws.join("kept.txt"), "changed\n");
        }
        let finish = [&args[..], &["--slot", "1"], needed].concat();
        let lost = if needed.is_empty() {
            ""
        } else {
            " --force can lose unsaved work."
        };
        let command = format!(".{lost} Finish with: ikarus {}", finish.join(" "));
        let stopped = t.error(&t.home, &[&args[..], given].concat(), &command);
        assert!(stopped["error"].as_str().unwrap().ends_with(&command));
        assert!(data.is_dir() && t.ws.is_dir());
        if given.is_empty() {
            let line = format!("release with: ikarus {}", finish.join(" "));
            t.error(&t.home, &args, &line);
            for action in ["remove", "forget"] {
                t.error(&t.home, &["workspace", action, path(&t.ws)], &line);
            }
        }
        mode(&parent, 0o700);
        let _ = fs::remove_file(t.tools.join("git"));
        t.ok(&t.home, &finish);
        assert!(!data.exists() && !t.ws.exists());
    }

    // A companion without Git's link needs a look by hand first, so no command is named.
    let (_, args) = slotted(&mut t, "slopmeister-duo", 1);
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let add = ["workspace", "repository", "add", "--workspace"];
    t.ok(
        &t.home,
        &[&add[..], &[path(&t.ws), "--repo", path(&repo)]].concat(),
    );
    let storage = t.ws.join(".slopmeister-repos");
    mode(&storage, 0o500);
    let stopped = t.error(&t.home, &args, "Inspect the directory");
    assert!(!stopped.to_string().contains("Finish with"), "{stopped}");
    mode(&storage, 0o700);
}

#[test]
fn slot_release_keeps_commits_of_a_lost_worktree() {
    let mut t = World::new("slopmeister-head");
    for (name, switch, gone) in [
        ("slopmeister-loose", &["switch", "--detach"][..], true),
        ("slopmeister-other", &["switch", "-c", "aside"], false),
    ] {
        let (data, args) = slotted(&mut t, name, 1);
        t.git(&t.ws, switch);
        t.git(&t.ws, &["commit", "--allow-empty", "-m", "Keep me"]);
        let commit = t.git(&t.ws, &["rev-parse", "HEAD"]).trim().to_owned();
        if gone {
            // A paused rebase keeps the first commit only in its own file.
            let rebase = "alias.pause=!git rebase --exec false HEAD~1 || true";
            t.git(&t.ws, &["-c", rebase, "pause"]);
            t.git(
                &t.ws,
                &["commit", "--amend", "--allow-empty", "-m", "Other"],
            );
            fs::remove_dir_all(&t.ws).unwrap();
        } else {
            fs::remove_file(t.ws.join(".git")).unwrap();
        }
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let force = [&args[..], &["--slot", "1", "--force"]].concat();
        let head = t.repo.join(".git/worktrees").join(name).join("HEAD");
        let saved = text(&head);
        put(&head, "");
        let damaged = t.error(&t.home, &force, "damaged");
        assert!(!damaged["error"].as_str().unwrap().contains("symbolic-ref"));
        put(&head, saved);
        let refused = t.error(&t.home, &force, &commit);
        assert!(data.join(".slot.env").is_file(), "{refused}");
        // Every printed command must work as it stands.
        let commands: Vec<_> = refused["error"]
            .as_str()
            .unwrap()
            .split(": ")
            .filter(|part| part.starts_with("git "))
            .map(|part| part.split(". ").next().unwrap().to_owned())
            .collect();
        assert_eq!(commands.len(), if gone { 3 } else { 1 }, "{refused}");
        for command in commands {
            let done = Command::new("sh").args(["-c", &command]).status().unwrap();
            assert!(done.success(), "{command}");
        }
        t.ok(&t.home, &force);
        assert!(!data.exists() && !t.ws.exists());
        assert!(
            t.git(&t.repo, &["branch", "--contains", &commit])
                .contains(if gone {
                    "slopmeister-loose-saved-2"
                } else {
                    "aside"
                })
        );
    }
}

#[test]
fn slot_release_checks_again_after_the_stack_stopped() {
    let mut t = World::new("slopmeister-late");
    let (data, args) = slotted(&mut t, "slopmeister-late", 1);
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let force = [&args[..], &["--slot", "1", "--force"]].concat();
    let admin = t.repo.join(".git/worktrees/slopmeister-late");
    fs::remove_file(t.ws.join(".git")).unwrap();
    fs::remove_file(t.ws.join(".slot.env")).unwrap();
    put(t.ws.join("notes.txt"), "keep me");
    let record = text(data.join(".slot.env"));

    // The record names the stack of a workspace in another repository.
    let other = t.root.join("else/.worktrees/slopmeister-late/compose.yml");
    put(
        data.join(".slot.env"),
        format!("{record}SLOT_COMPOSE={}\n", other.display()),
    );
    t.error(&t.home, &force, "slot owner mismatch");
    assert_eq!(t.ok(&t.home, &["slot", "status", path(&t.repo)]), json!(""));

    // Stopping the stack takes time, and a lock, a claim or a check can appear meanwhile.
    put(
        data.join(".slot.env"),
        format!(
            "{record}SLOT_COMPOSE={}\n",
            t.ws.join("compose.yml").display()
        ),
    );
    for (late, reason) in [
        (admin.join("locked"), "worktree is locked"),
        (admin.join("slopmeister-config/issue.json"), "issue claim"),
        (data.join("tester.json"), "check lease"),
        (t.ws.join("sub/.git"), "nested checkout"),
    ] {
        fs::create_dir_all(late.parent().unwrap()).unwrap();
        executable(
            t.tools.join("docker"),
            format!("#!/bin/sh\n: > '{}'\n", late.display()),
        );
        t.error(&t.home, &force, reason);
        assert_eq!(text(t.ws.join("notes.txt")), "keep me");
        fs::remove_file(late).unwrap();
    }
    let head = admin.join("HEAD");
    let saved = text(&head);
    let commit = t.git(&t.repo, &["rev-parse", "HEAD"]);
    executable(
        t.tools.join("docker"),
        format!("#!/bin/sh\necho {} > '{}'\n", commit.trim(), head.display()),
    );
    t.error(&t.home, &force, "detached");
    assert_eq!(text(t.ws.join("notes.txt")), "keep me");
    put(head, saved);
    executable(t.tools.join("docker"), "#!/bin/sh\n");
    t.ok(&t.home, &force);
    assert!(!data.exists() && !t.ws.exists());
}

#[test]
fn slot_release_finishes_inside_a_companion() {
    let mut t = World::new("slopmeister-pair");
    let repo = t.target("companion");
    put(repo.join("lost.txt"), "saved\n");
    t.git(&repo, &["add", "."]);
    t.git(&repo, &["commit", "-m", "Add file"]);
    let (data, args) = slotted(&mut t, "slopmeister-pair", 1);
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let add = ["workspace", "repository", "add", "--workspace"];
    let add = [&add[..], &[path(&t.ws), "--repo", path(&repo)]].concat();
    t.ok(&t.home, &add);
    // Companions go first, so a stopped removal can leave one with only some of its files.
    let tree = t.ws.join(".slopmeister-repos/companion");
    for file in ["lost.txt", "AGENTS.md"] {
        fs::remove_file(tree.join(file)).unwrap();
    }
    let slot = [&args[..], &["--slot", "1"]].concat();
    put(tree.join("notes.txt"), "keep me");
    t.error(&t.home, &slot, "unsaved work");
    fs::remove_file(tree.join("notes.txt")).unwrap();
    t.ok(&t.home, &slot);
    assert!(!data.exists() && !t.ws.exists());
}

#[test]
fn slot_release_refuses_the_record_of_a_namesake() {
    let mut t = World::new("slopmeister-twin");
    let (data, _) = slotted(&mut t, "slopmeister-twin", 1);
    let foreign = text(t.ws.join(".slot.env"));
    t.repo = t.target("second");
    let home = t.home.clone();
    let (own, args) = unseen(&home, || slotted(&mut t, "slopmeister-twin", 2));
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let saved = text(t.ws.join(".slot.env"));
    put(t.ws.join(".slot.env"), foreign);
    t.error(&t.home, &args, "slot owner mismatch");
    assert!(data.join(".slot.env").is_file() && own.is_dir() && t.ws.is_dir());
    put(t.ws.join(".slot.env"), saved);
    t.ok(&t.home, &args);
    assert!(data.is_dir() && !own.exists());
}

#[test]
fn slot_status_leaves_out_a_namesake_in_another_repository() {
    let mut t = World::new("slopmeister-same");
    let (data, _) = slotted(&mut t, "slopmeister-same", 1);
    let owner = std::mem::replace(&mut t.repo, t.root.join("unset"));
    t.repo = t.target("second");
    t.ws = t.repo.join(".worktrees/slopmeister-same");
    t.env.insert("TEST_WS", path(&t.ws).into());
    let args = ["--tool", "codex", "--model", "fixture-model"];
    let launched = unseen(&t.home, || t.launch(&args));
    assert_eq!(launched["ok"], true, "{launched}");
    let status = |repo: &Path| t.ok(&t.home, &["slot", "status", path(repo)]);
    assert_eq!(status(&t.repo), json!(""));
    assert_eq!(
        status(&owner),
        json!("slopmeister slot 1: slopmeister-same")
    );
    assert!(data.is_dir());
}

#[test]
fn slot_release_checks_allocation_and_worker() {
    let name = "slopmeister-slot";
    let mut t = World::new(name);
    let home = &t.home;
    let ws = &t.ws;
    let slots = home.join("slots");
    t.env.insert("SLOT_STATE_DIR", path(&slots).into());
    let target = [path(&t.repo), "slopmeister", name, "--slot", "2"];
    let up = [
        &["slot", "up"][..],
        &target,
        &[
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--confirm-timeout",
            "3",
        ],
    ]
    .concat();
    let data = slots.join("slopmeister-slot2");
    let overlay = home.join(".config/slop/overlay/plots/slopmeister/plot.toml");
    let base = free_ports();
    let port = base + 2;
    put(
        &overlay,
        PLOT.replace(
            "none = true",
            &format!("max = 2\n[slots.ports]\nSAMPLE_PORT = {base}"),
        ),
    );
    t.ok(home, &up);
    let file = ws.join(".slot.env");
    let allocation = text(&file);
    assert_eq!(allocation, text(data.join(".slot.env")));
    let assigned = format!("SAMPLE_PORT={port}");
    assert!(allocation.lines().any(|line| line == assigned));
    let down = [&["slot", "down"][..], &target].concat();
    assert_eq!(
        t.reply(home, &[&down[..], &["--force"]].concat())["ok"],
        false
    );
    assert!(data.exists());
    fs::remove_file(t.state.join("live")).unwrap();
    fs::write(
        &file,
        allocation.replace(&assigned, &format!("SAMPLE_PORT={}", port - 1)),
    )
    .unwrap();
    assert_eq!(t.reply(home, &down)["ok"], false);
    assert!(ws.exists() && data.exists());
    fs::write(file, allocation).unwrap();
    assert_eq!(
        t.reply(home, &["workspace", "remove", path(ws), "--force"])["ok"],
        false
    );
    t.ok(home, &down);
    assert!(!data.exists() && !ws.exists());
    assert!(
        !home
            .join(format!(
                ".local/state/slop/launch/{}.json",
                sha256(path(ws))
            ))
            .exists()
    );
}

/// The stand-in for the client checks its options and the rules of this planet.
fn client_world(name: &str, tool: &str) -> World {
    let mut t = World::new(name);
    let overlay = t.home.join(".config/slop/overlay");
    put(
        overlay.join("plots/slopmeister/plot.toml"),
        PLOT.replace("shipping = \"allow\"", "shipping = \"deny\""),
    );
    if tool == "opencode" {
        put(
            overlay.join("permissions.toml"),
            include_str!("../../../../assets/permissions.toml").replace(
                r#""glab auth", "glab config""#,
                r#""glab auth", "glab config", "fixture blocked""#,
            ),
        );
    }
    t.env.insert("TEST_TOOL", tool.into());
    t.env
        .insert("SLOPMEISTER_PROMPT_ROUTE", "bot:foreign".into());
    executable(
        t.tools.join(tool),
        format!("#!/bin/sh\nexec node \"{ROOT}/fixtures/session/client.cjs\" \"$@\"\n"),
    );
    t
}

#[test]
fn clients_require_the_rendered_guards() {
    for (tool, linked) in [("opencode", false), ("agy", false), ("agy", true)] {
        let name = format!("slopmeister-{tool}");
        let mut t = client_world(&name, tool);
        let home = &t.home;
        let args = ["--tool", tool, "--model", "fixture/model"];
        if tool == "opencode" {
            // The help text counts only when it names --standalone and the call ended without an error.
            for client in ["old", "broken"] {
                t.env.insert("TEST_OLD_CLIENT", client.into());
                let refused = t.launch(&args);
                assert!(
                    refused["error"]
                        .as_str()
                        .unwrap()
                        .contains("does not know --standalone")
                        && !t.ws.exists(),
                    "{client}: {refused}"
                );
            }
            t.env.remove("TEST_OLD_CLIENT");
            // Every start names a model. A model of the profile counts as named.
            let refused = t.launch(&args[..2]);
            assert!(
                refused["error"]
                    .as_str()
                    .unwrap()
                    .contains("OpenCode needs a model")
                    && !t.ws.exists(),
                "{refused}"
            );
            let profile = home.join(".config/slop/spine.toml");
            put(
                &profile,
                "[profile.default.worker]\nmodel='fixture/model'\n",
            );
            let named = t.launch(&[&args[..2], &["--preflight"]].concat());
            assert_eq!(named["ok"], true, "{named}");
            fs::remove_file(profile).unwrap();
        } else {
            let preflight = [&args[..], &["--preflight"]].concat();
            let refused = t.launch(&preflight);
            assert!(refused["error"].as_str().unwrap().contains("missing") && !t.ws.exists());
            let paths = slop_core::api::paths::Paths::new(home).unwrap();
            let digest = slop_core::api::release::Digest::try_from("0".repeat(64)).unwrap();
            let dist = slop_setup::api::workspace_tree(&paths, &digest).unwrap();
            // Install writes the agy guard hook together with the Codex config.
            for file in ["agy/settings.json", "codex/config.toml"] {
                put(home.join("dist").join(file), text(dist.join(file)));
            }
            let installed_bin = paths.data().join("current/slop");
            fs::set_permissions(&installed_bin, fs::Permissions::from_mode(0o755)).unwrap();
            symlink("../share/slop/current/slop", home.join(".local/bin/slop")).unwrap();
            // The real install merge adds its own denies and drops useG1Credits, which launch must accept.
            t.ok(home, &["install"]);
            let settings = home.join(".gemini/antigravity-cli/settings.json");
            let installed = read(&settings);
            assert!(installed.get("useG1Credits").is_none());
            assert!(
                installed["permissions"]["deny"].as_array().unwrap().len()
                    > read(dist.join("agy/settings.json"))["permissions"]["deny"]
                        .as_array()
                        .unwrap()
                        .len()
            );
            let check = t.launch(&preflight);
            assert_eq!(check["ok"], true, "{check}");
            let mut stale = installed.clone();
            stale["permissions"]["deny"]
                .as_array_mut()
                .unwrap()
                .remove(0);
            put(&settings, stale.to_string());
            assert!(
                t.launch(&preflight)["error"]
                    .as_str()
                    .unwrap()
                    .contains("missing required deny")
            );
            for value in [json!(true), json!("false"), Value::Null] {
                let mut paid = installed.clone();
                paid["useG1Credits"] = value;
                put(&settings, paid.to_string());
                assert!(
                    t.launch(&preflight)["error"]
                        .as_str()
                        .unwrap()
                        .contains("credits")
                );
            }
            assert!(!t.ws.exists());
            put(&settings, installed.to_string());
            if linked {
                let root = settings.parent().unwrap();
                let target = home.join("store");
                fs::rename(root, &target).unwrap();
                symlink(target, root).unwrap();
            }
        }
        let reply = if tool == "opencode" {
            // The window can keep the kickoff in its input field.
            t.env.insert("TEST_UNSENT", "1".into());
            let unsent = t.launch(&args);
            assert!(
                unsent["error"]
                    .as_str()
                    .unwrap()
                    .contains("press Enter there once"),
                "{unsent}"
            );
            t.env.remove("TEST_UNSENT");
            // A session of another folder is no proof, and neither is another session of this one.
            // An answer that still runs is none yet either.
            for other in ["TEST_FOREIGN", "TEST_OTHER", "TEST_RUNNING"] {
                t.env.insert(other, "1".into());
                let refused = t.launch(&["--confirm"]);
                assert!(
                    refused["error"]
                        .as_str()
                        .is_some_and(|e| e.contains("check the name of the model")),
                    "{other}: {refused}"
                );
                t.env.remove(other);
            }
            // A second worker that stays is refused, also with the shortest time to wait.
            let second = t.home.join("second");
            put(&second, "\n".repeat(1000));
            let short = [
                &["launch", path(&t.repo), "slopmeister", &name][..],
                &["--confirm"],
            ];
            let refused = t.reply(
                &t.home,
                &[&short.concat()[..], &["--confirm-timeout", "1"]].concat(),
            );
            assert_eq!(refused["ok"], false, "{refused}");
            assert!(
                refused["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("multiple client processes")),
                "{refused}"
            );
            // The same holds when it comes only after the launcher has read the session.
            fs::remove_file(&second).unwrap();
            t.env.insert("TEST_SECOND", "1000".into());
            let changed = t.launch(&["--confirm"]);
            assert!(
                changed["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("client changed during confirmation")),
                "{changed}"
            );
            // The kickoff arrived, but the provider refused the key. Its own words stay out.
            fs::remove_file(&second).unwrap();
            t.env.insert("TEST_SECOND", "0".into());
            t.env.insert("TEST_NO_KEY", "1".into());
            let refused = t.launch(&["--confirm"]);
            assert!(
                refused["error"].as_str().is_some_and(
                    |e| e.contains("provider.auth, status 401") && !e.contains("secret-output")
                ),
                "{refused}"
            );
            // A good answer after it counts, and a short second process does not stop the check.
            t.env.insert("TEST_NO_KEY", "repaired".into());
            t.env.insert("TEST_SECOND", "1".into());
            // The check waits when a short command of OpenCode still ends,
            // and when the kickoff arrives only after its first look.
            put(&second, "\n");
            t.env.insert("TEST_LATE", "1".into());
            // Several looks take more than the usual three seconds on a busy computer.
            // The second process is there for one look, because the check gives up after two seconds.
            let late = t.reply(
                &t.home,
                &[&short.concat()[..], &["--confirm-timeout", "60"]].concat(),
            );
            t.env.remove("TEST_LATE");
            t.env.remove("TEST_NO_KEY");
            t.env.remove("TEST_SECOND");
            late
        } else {
            t.launch(&args)
        };
        let session = match tool {
            "opencode" => text(t.home.join("imported")),
            _ => "00000000-0000-4000-8000-000000000002".into(),
        };
        assert_eq!(reply["result"]["session"], session, "{tool}: {reply}");
        let mailbox = t.state.join(format!("{name}.run"));
        assert_eq!(text(&mailbox).trim(), "run_fixture");
        assert_eq!(
            mailbox.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        t.ok(home, &["workspace", "check", "--verify-only", path(&t.ws)]);
        // The client checks that an order for this session takes only the delivery denies away.
        t.env.insert("TEST_SHIPS", "1".into());
        for order in [&["--redispatch", "--allow-shipping"][..], &["--redispatch"]] {
            let reply = t.launch(order);
            assert_eq!(reply["ok"], true, "{tool}: {reply}");
        }
        t.ok(
            &t.home,
            &["workspace", "check", "--verify-only", path(&t.ws)],
        );
        if tool == "opencode" {
            // Only a start needs --standalone. The running worker stays when its restart is refused.
            t.env.insert("TEST_OLD_CLIENT", "old".into());
            let refused = t.launch(&["--redispatch"]);
            assert!(
                refused["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("does not know --standalone")),
                "{refused}"
            );
            assert!(t.state.join("live").exists());
            let reloaded = t.launch(&["--reload"]);
            assert_eq!(reloaded["ok"], true, "{reloaded}");
            t.env.remove("TEST_OLD_CLIENT");
            ends_without_the_key(&mut t);
        }
    }
}

/// OpenCode can leave the kickoff in its input field. Only then the launcher presses Enter, once.
#[test]
fn an_unsent_kickoff_gets_one_enter_and_nothing_else_gets_one() {
    // What stands in the tab, what the session does and how often Enter is pressed.
    let cases = [
        ("kickoff", "", 0, true),
        ("kickoff", "until Enter", 1, true),
        ("kickoff", "stays", 1, false),
        ("short second process", "until Enter", 1, true),
        ("another text", "until Enter", 0, false),
        ("a text that changes", "until Enter", 0, false),
        ("question", "until Enter", 0, false),
        ("running session", "until Enter", 0, false),
        ("foreign process", "until Enter", 0, false),
        ("a new tab at each look", "until Enter", 0, false),
        ("second process", "until Enter", 0, false),
        (r#"tab {"handle":"term_other"}"#, "until Enter", 0, false),
        (r#"tab {"worktreePath":"/"}"#, "until Enter", 0, false),
        (r#"tab {"connected":false}"#, "until Enter", 0, false),
        (r#"tab {"writable":false}"#, "until Enter", 0, false),
        (r#"tab {"orphaned":true}"#, "until Enter", 0, false),
        (r#"tab {"incarnationId":null}"#, "until Enter", 0, false),
        (r#"screen {"handle":"term_other"}"#, "until Enter", 0, false),
        (r#"screen {"source":"log"}"#, "until Enter", 0, false),
        (r#"screen {"status":"exited"}"#, "until Enter", 0, false),
        (r#"screen {"limited":true}"#, "until Enter", 0, false),
    ];
    std::thread::scope(|s| {
        for (number, case) in cases.into_iter().enumerate() {
            s.spawn(move || check_enter(number, case));
        }
    });
}

fn check_enter(number: usize, (field, unsent, presses, sent): (&str, &str, usize, bool)) {
    let mut t = client_world(&format!("slopmeister-enter-{number}"), "opencode");
    t.env.insert("TEST_FIELD", field.into());
    if !unsent.is_empty() {
        t.env.insert("TEST_UNSENT", unsent.into());
    }
    // The kickoff counts as resting after five seconds, so the others wait longer than that.
    let wait = match (sent, presses) {
        (true, _) => "60",
        (_, 1) => "30",
        _ => "15",
    };
    let name = t.ws.file_name().unwrap().to_str().unwrap();
    let launch = ["launch", path(&t.repo), "slopmeister", name];
    let start = ["--tool", "opencode", "--model", "fixture/model"];
    let reply = t.reply(
        &t.home,
        &[&launch[..], &start, &["--confirm-timeout", wait]].concat(),
    );
    let lines = |file: &str| {
        fs::read_to_string(t.state.join(file))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let case = format!("{field}, {unsent}: {reply}");
    assert_eq!(reply["ok"], sent, "{case}");
    let entered = lines("entered");
    assert_eq!(entered.len(), presses, "{case}");
    if !sent {
        let says = if field == "second process" {
            "multiple client processes"
        } else {
            "press Enter there once"
        };
        assert!(reply["error"].as_str().unwrap().contains(says), "{case}");
    }
    if let [entered] = entered.as_slice() {
        let (call, time) = entered.rsplit_once(' ').unwrap();
        assert_eq!(call, "--terminal term_fixture --enter --json", "{case}");
        let rest = time.parse::<u64>().unwrap() - lines("reads")[0].parse::<u64>().unwrap();
        assert!(rest >= 5000, "{case}: {rest} ms");
    }
    if field == "another text" {
        // A later check of the same launch did not open the tab, so it presses nothing.
        t.env.insert("TEST_FIELD", "kickoff".into());
        let later = t.reply(
            &t.home,
            &[&launch[..], &["--confirm", "--confirm-timeout", "10"]].concat(),
        );
        assert_eq!(later["ok"], false, "{later}");
        assert!(lines("entered").is_empty(), "{later}");
    }
    if let Some(pid) = lines("window").first() {
        let _ = Command::new("kill").arg(pid).status();
    }
}

/// A start needs the key or a safe file that names its place. The end of a worker needs neither.
fn ends_without_the_key(t: &mut World) {
    const KEY: &str = "MISSING_OPENCODE_KEY";
    let handoff = t.ws.join("handoff.md");
    put(&handoff, "Next: go on.\n");
    put(
        t.home.join(".config/opencode/opencode.json"),
        r#"{"apiKey":"{env:MISSING_OPENCODE_KEY}"}"#,
    );
    let file = t.home.join(".config/slopmeister/opencode.env");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let safe = format!("{KEY}=op://secret-output/item/field\n");
    let unsafe_file = "missing or unsafe OpenCode reference file";
    for (state, expected) in [
        ("missing", unsafe_file),
        ("linked", unsafe_file),
        ("writable by others", unsafe_file),
        ("for another key", "missing OpenCode provider reference"),
    ] {
        let _ = fs::remove_file(&file);
        match state {
            "missing" => (),
            "linked" => {
                let other = t.root.join("other.env");
                put(&other, &safe);
                symlink(other, &file).unwrap();
            }
            "writable by others" => {
                put(&file, &safe);
                fs::set_permissions(&file, fs::Permissions::from_mode(0o622)).unwrap();
            }
            _ => put(&file, safe.replace(KEY, "OTHER_KEY")),
        }
        let refused = t.launch(&["--redispatch"]);
        assert!(
            refused["error"]
                .as_str()
                .is_some_and(|e| e.contains(expected)
                    && e.contains(&format!("{KEY} is not set in this shell"))
                    && e.contains("Start from a new shell")
                    && !e.contains("secret-output")),
            "{state}: {refused}"
        );
        let confirmed = t.launch(&["--confirm"]);
        assert_eq!(confirmed["ok"], true, "{state}: {confirmed}");
        assert!(t.state.join("live").exists(), "{state}");
        let ended = t.launch(&["--abandon", "--handoff", path(&handoff)]);
        assert_eq!(ended["result"]["abandoned"], true, "{state}: {ended}");
        assert!(!ended.to_string().contains("secret-output"), "{ended}");
        assert!(!t.state.join("live").exists(), "{state}");
        t.env.insert(KEY, "made-up".into());
        let again = t.launch(&["--redispatch"]);
        assert_eq!(again["ok"], true, "{state}: {again}");
        t.env.remove(KEY);
    }
}

#[test]
fn agy_launches_with_service_actions_and_opencode_refuses_clearly() {
    let name = "slopmeister-agy-actions";
    let mut t = World::new(name);
    let home = &t.home;
    let overlay = home.join(".config/slop/overlay");
    put(
        overlay.join("plots/slopmeister/plot.toml"),
        PLOT.replace(
            "[target]",
            "[target]\nservice_actions = [\"jira-read\", \"jira-write\"]",
        )
        .replace("shipping = \"allow\"", "shipping = \"deny\""),
    );
    let access_dir = home.join(".config/slopmeister/access/slopmeister");
    private_dir(&access_dir);
    let profile = json!({
        "action": "jira-read",
        "plot": "slopmeister",
        "account_id": "a".repeat(26),
        "vault_id": "b".repeat(26),
        "vault_name": "Example",
        "origin": "https://example.invalid",
        "expected_user": "reader",
        "pat_ref": "op://Example/Jira/pat",
        "token_file": "/unused"
    });
    let profile_path = access_dir.join("jira-read.json");
    put(&profile_path, profile.to_string());
    fs::set_permissions(&profile_path, fs::Permissions::from_mode(0o600)).unwrap();

    // OpenCode stays refused before creating a worktree, naming issue #286 and docs/opencode.md.
    executable(t.tools.join("opencode"), "#!/bin/sh\nexit 0\n");
    let oc_refused = t.launch(&["--tool", "opencode", "--model", "fixture/model"]);
    let oc_err = oc_refused["error"].as_str().unwrap_or_default();
    assert!(
        oc_err.contains("issue #286") && oc_err.contains("docs/opencode.md"),
        "expected clear opencode refusal, got {oc_refused}"
    );
    assert!(!t.ws.exists());

    // Prepare installed agy settings + guard hook, then launch agy with read + write service actions.
    t.env.insert("TEST_TOOL", "agy".into());
    t.env
        .insert("SLOPMEISTER_PROMPT_ROUTE", "bot:foreign".into());
    executable(
        t.tools.join("agy"),
        format!("#!/bin/sh\nexec node \"{ROOT}/fixtures/session/client.cjs\" \"$@\"\n"),
    );
    let paths = slop_core::api::paths::Paths::new(home).unwrap();
    let digest = slop_core::api::release::Digest::try_from("0".repeat(64)).unwrap();
    let dist = slop_setup::api::workspace_tree(&paths, &digest).unwrap();
    for file in ["agy/settings.json", "codex/config.toml"] {
        put(home.join("dist").join(file), text(dist.join(file)));
    }
    let installed_bin = paths.data().join("current/slop");
    fs::set_permissions(&installed_bin, fs::Permissions::from_mode(0o755)).unwrap();
    symlink("../share/slop/current/slop", home.join(".local/bin/slop")).unwrap();
    t.ok(home, &["install"]);

    let reply = t.launch(&["--tool", "agy", "--model", "fixture/model"]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    for rel in [
        ".agents/agy-settings.json",
        ".agents/service-actions/agy/jira-read/config.json",
        ".agents/service-actions/agy/jira-write/config.json",
        ".agents/plugins/slop-service-actions/plugin.json",
        ".agents/plugins/slop-service-actions/mcp_config.json",
    ] {
        let p = t.ws.join(rel);
        assert!(p.is_file(), "missing {rel}");
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o400);
    }
    let cmd = text(t.state.join(format!("{name}.command")));
    assert!(cmd.contains("--no-server"), "{cmd}");
    assert!(
        cmd.contains(&format!(
            "--settings {}",
            t.ws.join(".agents/agy-settings.json").display()
        )),
        "{cmd}"
    );
    t.ok(home, &["workspace", "check", "--verify-only", path(&t.ws)]);

    // A native write starts only when its plugin names the running release. An upgrade must move it.
    let mcp =
        t.ws.join(".agents/plugins/slop-service-actions/mcp_config.json");
    let before = read(&mcp);
    // The worker comes from a release that set no time limit for the tool.
    let mut older = before.clone();
    let server = older["mcpServers"]["jira_write"].as_object_mut().unwrap();
    assert_eq!(server.remove("timeoutSeconds"), Some(json!(2160)));
    let older = format!("{older}\n");
    fs::remove_file(&mcp).unwrap();
    put(&mcp, &older);
    fs::set_permissions(&mcp, fs::Permissions::from_mode(0o400)).unwrap();
    let state = t.config(&t.ws).join("state.json");
    let mut saved = read(&state);
    saved["files"][".agents/plugins/slop-service-actions/mcp_config.json"][0] =
        json!(slop_core::api::hex::sha256(older.as_bytes()));
    slop_core::api::state::save(&state, &saved).unwrap();
    fs::remove_file(paths.data().join("current")).unwrap();
    let next = release(
        home,
        b"#!/bin/sh\n# next\nexec \"$TEST_SLOP\" \"$@\"\n",
        true,
    );
    fs::remove_file(home.join(".gemini/antigravity-cli/conversation_summaries.db")).unwrap();
    let upgraded = t.launch(&["--redispatch", "--upgrade"]);
    assert_eq!(upgraded["result"]["confirmed"], true, "{upgraded}");
    let mut wanted = before.clone();
    wanted["mcpServers"]["jira_write"]["command"] =
        json!(paths.data().join("releases").join(&next).join("slop"));
    assert_ne!(before, wanted);
    assert_eq!(read(&mcp), wanted);
    assert_eq!(mcp.metadata().unwrap().permissions().mode() & 0o777, 0o400);
    t.ok(home, &["workspace", "check", "--verify-only", path(&t.ws)]);
}

#[test]
fn repin_codex_to_agy_installs_service_actions_and_pinned_settings() {
    let name = "slopmeister-repin-agy-actions";
    let mut t = World::new(name);
    let home = &t.home;
    let overlay = home.join(".config/slop/overlay");
    put(
        overlay.join("plots/slopmeister/plot.toml"),
        PLOT.replace(
            "[target]",
            "[target]\nservice_actions = [\"jira-read\", \"jira-write\"]",
        )
        .replace("shipping = \"allow\"", "shipping = \"deny\""),
    );
    let access_dir = home.join(".config/slopmeister/access/slopmeister");
    private_dir(&access_dir);
    let profile = json!({
        "action": "jira-read",
        "plot": "slopmeister",
        "account_id": "a".repeat(26),
        "vault_id": "b".repeat(26),
        "vault_name": "Example",
        "origin": "https://example.invalid",
        "expected_user": "reader",
        "pat_ref": "op://Example/Jira/pat",
        "token_file": "/unused"
    });
    let profile_path = access_dir.join("jira-read.json");
    put(&profile_path, profile.to_string());
    fs::set_permissions(&profile_path, fs::Permissions::from_mode(0o600)).unwrap();

    // Launch initial Codex worker: no agy settings or plugin files are emitted.
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let first = t.launch(&["--tool", "codex", "--model", "gpt-6.2-sol"]);
    assert_eq!(first["result"]["confirmed"], true, "{first}");
    assert!(!t.ws.join(".agents/agy-settings.json").exists());
    assert!(!t.ws.join(".agents/service-actions").exists());
    assert!(!t.ws.join(".agents/plugins").exists());

    // Prepare installed agy settings + guard hook, then switch Codex -> agy via --redispatch --repin.
    t.env.insert("TEST_TOOL", "agy".into());
    t.env.remove("TEST_MODEL");
    t.env
        .insert("SLOPMEISTER_PROMPT_ROUTE", "bot:foreign".into());
    executable(
        t.tools.join("agy"),
        format!("#!/bin/sh\nexec node \"{ROOT}/fixtures/session/client.cjs\" \"$@\"\n"),
    );
    let paths = slop_core::api::paths::Paths::new(home).unwrap();
    let digest = slop_core::api::release::Digest::try_from("0".repeat(64)).unwrap();
    let dist = slop_setup::api::workspace_tree(&paths, &digest).unwrap();
    for file in ["agy/settings.json", "codex/config.toml"] {
        put(home.join("dist").join(file), text(dist.join(file)));
    }
    let installed_bin = paths.data().join("current/slop");
    fs::set_permissions(&installed_bin, fs::Permissions::from_mode(0o755)).unwrap();
    symlink("../share/slop/current/slop", home.join(".local/bin/slop")).unwrap();
    t.ok(home, &["install"]);

    let switched = t.launch(&[
        "--redispatch",
        "--repin",
        "--tool",
        "agy",
        "--model",
        "fixture/model",
    ]);
    assert_eq!(switched["result"]["confirmed"], true, "{switched}");
    for rel in [
        ".agents/agy-settings.json",
        ".agents/service-actions/agy/jira-read/config.json",
        ".agents/service-actions/agy/jira-write/config.json",
        ".agents/plugins/slop-service-actions/plugin.json",
        ".agents/plugins/slop-service-actions/mcp_config.json",
    ] {
        let p = t.ws.join(rel);
        assert!(p.is_file(), "missing {rel} after --repin --tool agy");
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o400);
    }
    let write_cfg = read(t.ws.join(".agents/service-actions/agy/jira-write/config.json"));
    assert_eq!(write_cfg["native"]["tool"], "agy");
    assert_eq!(write_cfg["native"]["workspace"], json!(t.ws));
    let cmd = text(t.state.join(format!("{name}.command")));
    assert!(cmd.contains("--no-server"), "{cmd}");
    assert!(
        cmd.contains(&format!(
            "--settings {}",
            t.ws.join(".agents/agy-settings.json").display()
        )),
        "{cmd}"
    );
    t.ok(home, &["workspace", "check", "--verify-only", path(&t.ws)]);
}

#[test]
fn omitted_tool_preflights_claude() {
    let name = "slopmeister-default";
    let t = World::new(name);
    let home = &t.home;
    put(
        home.join(".config/slop/overlay/plots/slopmeister/plot.toml"),
        PLOT.replace("none = true", "max = 2\n[slots.ports]\nSAMPLE_PORT = 40000"),
    );
    let repo = path(&t.repo);
    for args in [
        &["launch", repo, "slopmeister", name][..],
        &["launch", "slopmeister", name, "--directory"],
        &["slot", "up", repo, "slopmeister", name, "--slot", "1"],
    ] {
        let result = t.ok(home, &[args, &["--preflight"]].concat());
        assert_eq!(result["worker"]["tool"], "claude", "{args:?} {result}");
        assert!(!Path::new(result["workspace"].as_str().unwrap()).exists());
    }
}

#[test]
fn managed_directory_uses_plot_model_and_trusts_hooks_before_open() {
    let spine: toml::Table = toml::from_str(include_str!("../../../../assets/spine.toml")).unwrap();
    let default = spine["tier"]["default"]["claude"]["model"]
        .as_str()
        .unwrap();
    for tool in ["claude", "codex"] {
        let name = "slopmeister-folder";
        let mut t = World::new(name);
        let (bot, _guard) = manager(&mut t);
        t.ws = t.root.join("sessions").join(name);
        t.env.insert("TEST_WS", path(&t.ws).into());
        t.env.insert("TEST_TOOL", tool.into());
        let mut args = vec![
            "launch",
            "slopmeister",
            name,
            "--directory",
            "--managed-by",
            "bot:sample",
            "--confirm-timeout",
            "3",
        ];
        if tool == "claude" {
            private_dir(&t.root.join("claude/projects"));
            t.env.insert("TEST_MODEL", default.into());
        } else {
            args.extend(["--tool", "codex", "--model", "fixture-model"]);
        }
        let client = if tool == "claude" {
            t.tools.join(tool)
        } else {
            t.home.join(".local/bin/codex")
        };
        executable(
            client,
            r#"#!/bin/sh
if test "$1" = agents; then echo '[]'; exit 0; fi
test "$SLOPMEISTER_SECRET_BROKER" = 1 || exit 3
command -v op > "$HOME/selected"
"#,
        );
        executable(t.home.join(".local/bin/op"), "#!/bin/sh\nexit 88\n");
        let reply = t.ok(&bot, &args);
        assert_eq!(reply["confirmed"], true);
        assert_eq!(reply["tool"], tool);
        let selected = PathBuf::from(text(t.home.join("selected")).trim());
        let pinned = t
            .home
            .join(".local/share/slop/current/slop")
            .canonicalize()
            .unwrap();
        assert_eq!(fs::read_link(selected).unwrap(), pinned);
    }
}

/// Starts a worker and returns the environment that its client got.
fn session(t: &mut World, own: &[(&'static str, &str)]) -> BTreeMap<String, String> {
    fs::remove_file(t.home.join(".local/share/slop/current")).unwrap();
    // The program knows by its name that it is `op`.
    let program =
        b"#!/bin/sh\ncase $0 in */op) set -- op \"$@\" ;; esac\nexec \"$TEST_SLOP\" \"$@\"\n";
    release(&t.home, program, true);
    executable(
        t.home.join(".local/bin/codex"),
        "#!/bin/sh\nenv -0 > \"$HOME/session\"\n",
    );
    executable(t.home.join(".local/bin/op"), "#!/bin/sh\necho other\n");
    t.env.insert("TEST_TOOL", "codex".into());
    for (name, value) in own {
        t.env.insert(name, (*value).into());
    }
    let reply = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    assert!(reply["result"].get("warnings").is_none(), "{reply}");
    let saved = text(t.home.join("session"));
    let vars = saved
        .split_terminator('\0')
        .map(|v| v.split_once('=').unwrap());
    vars.map(|(k, v)| (k.to_owned(), v.to_owned())).collect()
}

/// What a new shell of that session prints. It must not say anything else.
fn shell(env: &BTreeMap<String, String>, args: &[&str]) -> String {
    let mut cmd = Command::new(args[0]);
    cmd.env_clear().envs(env).args(&args[1..]);
    // Ubuntu's own zshrc complains when anyone may write to a completion folder, as on GitHub.
    let out = cmd.env("skip_global_compinit", "1").output().unwrap();
    assert!(
        out.status.success() && out.stderr.is_empty(),
        "{args:?} {out:?}"
    );
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

const FIND: &str = "command -v op";

#[test]
fn a_new_shell_finds_the_op_of_its_session_after_the_files_of_the_user() {
    let mut t = World::new("slopmeister-shells");
    let first = "export PATH=\"$HOME/.local/bin:$PATH\"\n";
    for file in [".zshenv", ".zprofile", ".zshrc", ".zlogin", ".bash_profile"] {
        put(t.home.join(file), first);
    }
    let mut env = session(&mut t, &[]);
    let pin = env["PATH"].split(':').next().unwrap().to_owned();
    let op = format!("{pin}/op");
    assert!(op.contains("/.local/state/slop/op-"), "{op}");
    for shell_and_form in [
        &["/bin/zsh", "-c"][..],
        &["/bin/zsh", "-lc"],
        &["/bin/zsh", "-ic"],
        &["/bin/zsh", "-lic"],
        &["/bin/zsh", "-o", "pipefail", "-euc"],
        &["/bin/bash", "-c"],
        &["/bin/bash", "-lc"],
        &["/bin/bash", "-o", "pipefail", "-euc"],
        &["/bin/bash", "-o", "pipefail", "-elc"],
    ] {
        let found = shell(&env, &[shell_and_form, &[FIND]].concat());
        assert_eq!(found, op, "{shell_and_form:?}");
    }
    // The system file of macOS changes PATH between the first and the second file of the user.
    let system = "source $ZDOTDIR/.zshenv; PATH=$HOME/.local/bin:$PATH; source $ZDOTDIR/.zprofile";
    let system = format!("{system}; {FIND}");
    assert_eq!(shell(&env, &["/bin/zsh", "-fc", &system]), op);
    // An empty PATH must not become one that ends in the current folder.
    let empty = "source $ZDOTDIR/.zshenv; PATH=; source $ZDOTDIR/.zlogout; echo $PATH";
    assert_eq!(shell(&env, &["/bin/zsh", "-fc", empty]), pin);
    let nested = "/bin/bash -lc '/bin/zsh -lc \"command -v op\"'";
    assert_eq!(shell(&env, &["/bin/zsh", "-c", nested]), op);

    // This op asks for the identity of the session and refuses without it.
    let config = t.home.join(".config/slop/config.toml");
    put(
        &config,
        "[features]\nonepassword=true\nhome_assistant=true\n",
    );
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let tiers = t.home.join(".config/slopmeister/op/tiers.json");
    put(&tiers, r#"{"tier-one":[],"tier-two":[{"name":"T2"}]}"#);
    fs::set_permissions(&tiers, fs::Permissions::from_mode(0o600)).unwrap();
    let runtime = t.home.join("runtime");
    private_dir(&runtime);
    env.insert("XDG_RUNTIME_DIR".into(), path(&runtime).into());
    // The provider that would get the request is made up too.
    let provider = t.root.join("provider");
    executable(provider.join("op"), "#!/bin/sh\necho asked\n");
    let shell_path = env["PATH"].clone();
    env.insert(
        "PATH".into(),
        shell_path.replacen(':', &format!(":{}:", provider.display()), 1),
    );
    fs::remove_dir_all(t.home.join(".local/state/slop/launch")).unwrap();
    let ask = "LOOKUP=op://T2/Demo/value op tier-two --reason 'Check the identity' -- op run -- /bin/echo ran";
    let mut cmd = Command::new("/bin/zsh");
    let out = cmd
        .env_clear()
        .envs(&env)
        .args(["-c", ask])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    let refused = "op: launcher identity unavailable: no record";
    assert!(error.contains(refused), "{error}");

    // A command that puts an op of its own first keeps it.
    let own = t.root.join("own");
    executable(own.join("op"), "#!/bin/sh\necho own\n");
    put(t.home.join(".zshenv"), "");
    env.insert("PATH".into(), format!("{}:{}", own.display(), env["PATH"]));
    for program in ["/bin/zsh", "/bin/bash"] {
        assert_eq!(shell(&env, &[program, "-euc", "op"]), "own", "{program}");
    }
    // Without these files and without a home a shell still opens.
    let files = PathBuf::from(env["ZDOTDIR"].clone());
    env.remove("HOME");
    for gone in [false, true] {
        for program in ["/bin/zsh", "/bin/bash"] {
            assert_eq!(
                shell(&env, &[program, "-euc", "op"]),
                "own",
                "{program} {gone}"
            );
        }
        if !gone {
            fs::remove_dir_all(&files).unwrap();
        }
    }
}

#[test]
fn a_session_keeps_the_zdotdir_and_bash_env_of_the_user() {
    let mut t = World::new("slopmeister-own-shell");
    let first = "export PATH=\"$HOME/.local/bin:$PATH\"\n";
    put(t.home.join("z/.zshenv"), format!("{first}OWN=env\n"));
    put(t.home.join("z/.zshrc"), "OWN=\"$OWN rc $ZDOTDIR\"\n");
    put(t.home.join("own env"), format!("{first}OWN=bash\n"));
    let dir = t.home.join("z");
    let own = [("ZDOTDIR", path(&dir)), ("BASH_ENV", "$HOME/own env")];
    let mut env = session(&mut t, &own);
    let op = format!("{}/op", env["PATH"].split(':').next().unwrap());
    let files = PathBuf::from(env["ZDOTDIR"].clone());
    let history = |dir: &Path| path(&dir.join(".zsh_history")).to_owned();
    let print = "echo \"$OWN $HISTFILE\"; command -v op";
    let wanted = format!("env rc {} {}\n{op}", dir.display(), history(&dir));
    // The second round is a session that was started from the first one.
    for round in 0..2 {
        // The system file of macOS names the history this way.
        env.insert("HISTFILE".into(), history(&files));
        assert_eq!(shell(&env, &["/bin/zsh", "-ic", print]), wanted, "{round}");
        let nested = format!("/bin/zsh -ic '{print}'");
        assert_eq!(shell(&env, &["/bin/zsh", "-c", &nested]), wanted, "{round}");
        env.remove("HISTFILE");
        for form in ["-c", "-lc"] {
            let found = shell(&env, &["/bin/bash", form, print]);
            assert_eq!(found, format!("bash \n{op}"), "{form} {round}");
        }
        shell(
            &env,
            &[path(&t.state.join("slopmeister-own-shell.command"))],
        );
        let saved = text(t.home.join("session"));
        env = saved
            .split_terminator('\0')
            .map(|v| v.split_once('=').unwrap())
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
    }

    // Bash itself does not run a command that follows a quote in this value.
    env.insert("IKARUS_BASH_ENV".into(), "x\"; echo ran; \"".into());
    assert_eq!(shell(&env, &["/bin/bash", "-c", FIND]), op);

    // Each start writes the files again and follows no link.
    assert_eq!(
        files.metadata().unwrap().permissions().mode() & 0o777,
        0o700
    );
    let file = files.join(".zshenv");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let good = text(&file);
    fs::write(&file, "exit 9\n").unwrap();
    let again = ["--tool", "codex", "--redispatch"];
    assert_eq!(t.launch(&again)["result"]["confirmed"], true);
    assert_eq!(text(&file), good);
    fs::remove_file(&file).unwrap();
    symlink(t.home.join("z/.zshenv"), &file).unwrap();
    let refused = t.launch(&again);
    let error = refused["error"].as_str().unwrap_or_default();
    assert!(error.contains("unsafe launch file"), "{refused}");
    assert!(text(t.home.join("z/.zshenv")).ends_with("OWN=env\n"));
}

#[test]
fn a_launch_names_another_op_before_the_worker_starts() {
    let mut t = World::new("slopmeister-other-op");
    let other = t.home.join(".local/bin/op");
    executable(other.clone(), "#!/bin/sh\necho other\n");
    // This shell has files that Ikarus does not know. It names a relative path only as a login shell.
    let own = t.tools.join("own-shell");
    let start = "#!/bin/sh\n[ \"$1\" = -lc ] || exit\nPATH=\".local/bin:$PATH\"\n";
    executable(own.clone(), format!("{start}eval \"$2\"\n"));
    t.env.insert("SHELL", path(&own).into());
    let args = ["--tool", "codex", "--model", "fixture-model"];
    let state = t.home.join(".local/state/slop");
    // On macOS the folder for temporary files is behind a link.
    symlink(&t.tools, t.root.join("a:link")).unwrap();
    t.env.insert("TMPDIR", path(&t.root.join("a:link")).into());
    let ready = t.launch(&[&args[..], &["--preflight"]].concat());
    let warnings = ready["result"]["warnings"].as_array().unwrap();
    let said = |n: usize| warnings[n].as_str().unwrap();
    assert_eq!(warnings.len(), 2, "{ready}");
    let start_of = |form: &str| format!("{} {form} finds ", own.display());
    assert!(said(0).starts_with(&(start_of("-c") + "an op that it does not name")));
    assert!(
        said(1).starts_with(&(start_of("-lc") + path(&other))),
        "{ready}"
    );
    let left = |dir: &Path| {
        let names = dir.read_dir().unwrap().map(|e| e.unwrap().file_name());
        names
            .filter(|n| {
                let name = n.to_string_lossy();
                name.starts_with("shell-") || name.starts_with(".tmp")
            })
            .count()
    };
    assert_eq!(left(&state), 0);

    // The launcher dies when it asks for the terminal, so it said this before the worker could start.
    t.env.insert("TEST_KILL", "terminal create".into());
    executable(
        own,
        format!("{start}alias op='hidden-value op'\neval \"$2\"\n"),
    );
    let name = t.ws.file_name().unwrap().to_str().unwrap().to_owned();
    let repo = path(&t.repo).to_owned();
    let mut cmd = t.cmd(&t.home, SLOP);
    cmd.args(["launch", &repo, "slopmeister", &name]).args(args);
    let out = run_with_input(&mut cmd, t.kickoff);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        said.contains("finds an alias or function named op"),
        "{said}"
    );
    assert!(!said.contains("hidden-value"), "{said}");
}

#[test]
fn omitted_tool_keeps_profile_refusal() {
    let t = World::new("slopmeister-pinned");
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.slopmeister]\nprofile = \"pinned\"\n[profile.pinned.worker]\ntool = \"codex\"\ntier = \"kind\"\n",
    );
    let refused = t.launch(&["--preflight"]);
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|e| e.contains("profile and client disagree")),
        "{refused}"
    );
    let pinned = t.launch(&["--tool", "codex", "--preflight"]);
    assert_eq!(pinned["result"]["worker"]["tool"], "codex", "{pinned}");
    assert!(!t.ws.exists());
}

#[test]
fn trust_and_identity_precede_terminal_creation() {
    for case in [
        "identity",
        "hook",
        "flag",
        "link",
        "writable",
        "shared-link",
        "op",
    ] {
        let t = World::new("slopmeister-refuse");
        let tool = if matches!(case, "link" | "writable" | "shared-link") {
            "claude"
        } else {
            "codex"
        };
        let expected = match case {
            "op" => {
                let current = fs::read_link(t.home.join(".local/share/slop/current")).unwrap();
                let digest = current.file_name().unwrap().to_str().unwrap();
                let path = t.home.join(format!(".local/state/slop/op-{digest}"));
                private_dir(&path);
                symlink(t.home.join(".local/bin/op"), path.join("op")).unwrap();
                "unsafe pinned op directory"
            }
            "identity" => {
                let launch = t.home.join(".local/state/slop/launch");
                private_dir(&launch);
                symlink(
                    t.root.join("missing"),
                    launch.join(format!("{}.json", sha256(path(&t.ws)))),
                )
                .unwrap();
                "identity"
            }
            "shared-link" => {
                let target = t.root.join("shared");
                private_dir(&target);
                fs::set_permissions(&target, fs::Permissions::from_mode(0o770)).unwrap();
                symlink(target, t.root.join("claude/projects")).unwrap();
                "unsafe transcript directory"
            }
            "writable" => {
                let projects = t.root.join("claude/projects");
                private_dir(&projects);
                fs::set_permissions(projects, fs::Permissions::from_mode(0o707)).unwrap();
                "unsafe transcript directory"
            }
            "hook" | "flag" => {
                let id = if case == "flag" {
                    "/<session-flags>/config.toml:permission_request:0:0".to_owned()
                } else {
                    format!("{}/.codex/hooks.json:pre_tool_use:0:0", t.ws.display())
                };
                put(
                    t.root.join("codex/config.toml"),
                    format!("[hooks.state.{}]\nenabled=false\n", json!(id)),
                );
                "conflicting Codex hook trust"
            }
            _ => {
                let projects = t.root.join("claude/projects");
                private_dir(&projects);
                symlink(t.root.join("vault"), projects.join("nested")).unwrap();
                "unsafe transcript entry"
            }
        };
        let reply = t.launch(&["--tool", tool, "--model", "fixture-model"]);
        let error = reply["error"].as_str().unwrap_or_default();
        assert!(error.contains(expected), "{case}: {reply}");
        assert!(!t.state.join("live").exists());
        if matches!(
            case,
            "identity" | "link" | "writable" | "shared-link" | "op"
        ) {
            assert!(
                !t.ws.exists(),
                "{case} should refuse before creating workspace"
            );
        } else {
            assert!(
                error.contains("exists:") && error.contains("--redispatch"),
                "{case}: {reply}"
            );
        }
    }
}

#[test]
fn linked_claude_root_confirms_delivery() {
    let mut t = World::new("slopmeister-linked");
    t.env.insert("TEST_TOOL", "claude".into());
    let root = t.root.join("linked-projects");
    private_dir(&root);
    symlink(&root, t.root.join("claude/projects")).unwrap();
    let reply = t.launch(&["--model", "fixture-model"]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    assert_eq!(
        read(t.home.join(format!(
            ".local/state/slop/launch/{}.json",
            sha256(path(&t.ws))
        )))["session_id"],
        reply["result"]["session"]
    );
}

#[test]
fn hook_trust_precedes_start_even_in_trusted_repo() {
    check_worktree_hooks(false);
}

#[test]
#[ignore = "needs Codex app-server in PATH, no login"]
fn native_codex_hooks() {
    check_worktree_hooks(true);
}

fn check_worktree_hooks(native: bool) {
    let mut t = World::new("slopmeister-hooks");
    t.env.insert("TEST_TOOL", "codex".into());
    executable(
        t.home.join(".local/bin/codex"),
        r#"#!/bin/sh
printf '%s\0' "$@" > "$PLOT_SESSION_STATE_DIR/args"
"#,
    );
    let saved = format!(
        "# keep\n[projects.{}]\ntrust_level='trusted'\n",
        json!(t.repo)
    );
    let config = t.root.join("codex/config.toml");
    put(&config, &saved);
    let reply = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    assert!(text(config).starts_with(&saved));

    let settings = || {
        text(t.state.join("args"))
            .split('\0')
            .filter(|arg| arg.starts_with("hooks."))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let flags = settings();
    let opts: Value = toml::from_str(&flags).unwrap();
    assert_eq!(opts["hooks"].as_object().unwrap().len(), 4);
    assert_eq!(opts["hooks"]["state"].as_object().unwrap().len(), 3);
    let file = t.ws.join(".codex/hooks.json");
    let hooks = read(&file);
    let store: toml::Table = toml::from_str(&text(t.root.join("codex/config.toml"))).unwrap();
    assert_eq!(store["hooks"]["state"].as_table().unwrap().len(), 3);
    for (event, name) in [
        ("PreToolUse", "pre_tool_use"),
        ("PermissionRequest", "permission_request"),
        ("Stop", "stop"),
    ] {
        assert_eq!(opts["hooks"][event], hooks["hooks"][event]);
        let key = format!("/<session-flags>/config.toml:{name}:0:0");
        let project = format!("{}:{name}:0:0", path(&file));
        assert_eq!(
            opts["hooks"]["state"][&key]["trusted_hash"].as_str(),
            store["hooks"]["state"][&project]["trusted_hash"].as_str()
        );
        assert!(store["hooks"]["state"].get(&key).is_none());
    }
    let restart = || {
        t.launch(&[
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--redispatch",
        ])
    };
    let original = text(&file);
    let calls = || {
        text(t.state.join("calls"))
            .matches("terminal create")
            .count()
    };
    fs::write(&file, original.replace("hook guard", "hook foreign")).unwrap();
    let refused = restart();
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|s| s.contains("configuration changed")),
        "{refused}"
    );
    assert_eq!(calls(), 1);
    assert!(t.state.join("live").exists());
    fs::write(&file, original).unwrap();
    let reply = restart();
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    assert_eq!(calls(), 2);
    assert_eq!(settings(), flags);
    if native {
        assert!(t.ws.join(".git").is_file());
        native_list(&t, &opts);
    }
}

fn native_list(t: &World, opts: &Value) {
    use std::io::{BufRead, BufReader};
    let mut cmd = Command::new("codex");
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &t.home)
        .env("CODEX_HOME", t.root.join("codex"))
        .current_dir(&t.ws)
        .args([
            "app-server",
            "-c",
            "features.daemon_auto_start=false",
            "-c",
            "features.remote_plugin=false",
            "-c",
            r#"project_root_markers=["AGENTS.md"]"#,
        ]);
    for setting in text(t.state.join("args"))
        .split('\0')
        .filter(|arg| arg.starts_with("hooks."))
    {
        cmd.args(["-c", setting]);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for message in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"test","version":"1"},"capabilities":{"experimentalApi":true}}}),
        json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
        json!({"jsonrpc":"2.0","id":2,"method":"hooks/list","params":{"cwds":[t.ws]}}),
    ] {
        writeln!(input, "{message}").unwrap();
    }
    let answer = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap())
        .find(|row| row["id"] == 2);
    drop(input);
    child.wait().unwrap();
    let result = answer.expect("Codex exited without a hooks/list response");
    let row = &result["result"]["data"][0];
    assert_eq!(row["cwd"], json!(t.ws));
    let hooks = row["hooks"].as_array().unwrap();
    assert_eq!(hooks.len(), 3);
    for (key, state) in opts["hooks"]["state"].as_object().unwrap() {
        let hook = hooks
            .iter()
            .find(|h| h["key"] == *key)
            .expect("missing pinned hook");
        assert_eq!(hook["enabled"], true);
        assert_eq!(hook["trustStatus"], "trusted");
        assert_eq!(hook["currentHash"], state["trusted_hash"]);
    }
}

#[test]
fn slot_port_conflicts() {
    check_port_conflicts("127.0.0.1");
    if std::net::TcpListener::bind("[::1]:0").is_ok() {
        check_port_conflicts("::1");
    }
}

fn check_port_conflicts(ip: &str) {
    use std::net::TcpListener;
    let (mut first, second, mut port) = (0..100)
        .find_map(|_| {
            let first = TcpListener::bind((ip, 0)).unwrap();
            let port = first.local_addr().unwrap().port();
            if port < 1025 {
                return None;
            }
            // A loopback-only bind can miss a connection on another interface.
            let second = TcpListener::bind(("0.0.0.0", port.checked_add(1)?)).ok()?;
            Some((first, second, port))
        })
        .unwrap();
    let name = "slopmeister-busy";
    let mut t = World::new(name);
    let slots = t.home.join("slots");
    t.env.insert("SLOT_STATE_DIR", path(&slots).into());
    let overlay = t
        .home
        .join(".config/slop/overlay/plots/slopmeister/plot.toml");
    put(
        &overlay,
        PLOT.replace(
            "none = true",
            &format!("max = 2\n[slots.ports]\nAPP_PORT = {}", port - 1),
        ),
    );
    let up = [
        "slot",
        "up",
        path(&t.repo),
        "slopmeister",
        name,
        "--tool",
        "codex",
        "--model",
        "fixture-model",
        "--confirm-timeout",
        "3",
    ];
    let conflict = format!("port {port} unavailable");
    t.error(&t.home, &[&up[..], &["--slot", "1"]].concat(), &conflict);
    let busy = t.error(&t.home, &up, &conflict);
    assert!(
        busy["error"]
            .as_str()
            .unwrap()
            .contains(&format!("port {} unavailable", port + 1)),
        "{busy}"
    );
    assert!(!t.ws.exists());
    drop(second);
    // Slot 2's released port can be taken before `slot up` binds it; hold slot 1 and retry only on that race.
    let mut last = Value::Null;
    let mut allocated = false;
    for attempt in 0..16 {
        let reply = t.reply(&t.home, &up);
        if reply["ok"] == true {
            allocated = true;
            break;
        }
        let first_busy = format!("port {port} unavailable");
        let second_busy = format!("port {} unavailable", port + 1);
        assert!(
            reply["error"]
                .as_str()
                .is_some_and(|e| e.contains(&first_busy) && e.contains(&second_busy)),
            "{up:?} {reply}"
        );
        assert!(!t.ws.exists() && !slots.join("slopmeister-slot1").exists());
        last = reply;
        if attempt + 1 < 16 {
            let (next_first, next_port) = (0..100)
                .find_map(|_| {
                    let listener = TcpListener::bind((ip, 0)).ok()?;
                    let candidate = listener.local_addr().ok()?.port();
                    if candidate < 1025 || candidate.checked_add(1).is_none() {
                        return None;
                    }
                    Some((listener, candidate))
                })
                .unwrap();
            first = next_first;
            port = next_port;
            put(
                &overlay,
                PLOT.replace(
                    "none = true",
                    &format!("max = 2\n[slots.ports]\nAPP_PORT = {}", port - 1),
                ),
            );
        }
    }
    assert!(allocated, "slot up failed after 16 port attempts: {last}");
    let env = text(t.ws.join(".slot.env"));
    assert!(env.contains("SLOT=2\n"), "{env}");
    assert!(env.contains(&format!("APP_PORT={}\n", port + 1)), "{env}");
    assert!(!slots.join("slopmeister-slot1").exists());
    drop(first);
}

#[test]
fn slot_setup_recovery() {
    let name = "slopmeister-repair";
    let mut t = World::new(name);
    let slots = t.home.join("slots");
    let data = slots.join("slopmeister-slot1");
    t.env.insert("SLOT_STATE_DIR", path(&slots).into());
    private_dir(&t.state);
    let base = free_ports();
    let port = base + 1;
    put(
        t.home
            .join(".config/slop/overlay/plots/slopmeister/plot.toml"),
        PLOT.replace(
            "none = true",
            &format!(
                "max = 1\nsetup = ['sh', 'prepare.sh']\n[slots.ports]\nAPP_PORT = {base}\n[target.readiness]\nfiles = ['.env.local']"
            ),
        ),
    );
    put(
        t.repo.join("prepare.sh"),
        r#"set -eu
test ! -e "$PLOT_SESSION_STATE_DIR/live"
echo "$APP_PORT" >> attempts
if test -f allow; then echo "APP_PORT=$APP_PORT" > .env.local; fi
test -s .env.local || { echo 'seed failed: missing .env.local' >&2; exit 23; }
"#,
    );
    t.git(&t.repo, &["add", "prepare.sh"]);
    t.git(&t.repo, &["commit", "-m", "Add setup hook"]);
    let target = [
        path(&t.repo),
        "slopmeister",
        name,
        "--tool",
        "codex",
        "--model",
        "fixture-model",
        "--confirm-timeout",
        "3",
    ];
    let up = [&["slot", "up"][..], &target].concat();
    let failure = t.error(&t.home, &up, "slot setup exited 23");
    let retry = [&["launch"][..], &target, &["--redispatch"]].concat();
    let env = t.ws.join(".slot.env");
    let allocation = text(&env);
    let output = t.ws.join(".env.local");
    let marker = data.join("prepared.json");
    assert!(!output.exists());
    assert_eq!(read(&marker)[0], false);
    assert_eq!(text(data.join(".slot.env")), allocation);
    assert!(!t.state.join("live").exists());
    fs::remove_file(&env).unwrap();
    t.error(&t.home, &retry, "missing");
    put(&env, &allocation);
    put(data.join("tester.json"), "{}");
    t.error(&t.home, &retry, "lease");
    fs::remove_file(data.join("tester.json")).unwrap();
    let altered = format!("{allocation}UNDECLARED=1\n");
    for file in [&env, &data.join(".slot.env")] {
        put(file, &altered);
    }
    t.error(&t.home, &retry, "differs from declaration");
    put(&env, &allocation);
    put(data.join(".slot.env"), &allocation);
    let declaration = t
        .home
        .join(".config/slop/overlay/plots/slopmeister/plot.toml");
    let original = text(&declaration);
    put(
        &declaration,
        original.replace("setup = ['sh', 'prepare.sh']", ""),
    );
    t.error(&t.home, &retry, "declaration changed");
    put(&declaration, original);
    t.error(
        &t.home,
        &[&retry[..], &["--preflight"]].concat(),
        "preparation pending",
    );
    let failed_retry = t.error(&t.home, &retry, "slot setup exited 23");
    assert!(!t.state.join("live").exists());
    let log = data.join("setup.log");
    assert!(failed_retry["error"].as_str().unwrap().contains(path(&log)));
    assert!(failure["error"].as_str().unwrap().contains(path(&log)));
    assert!(text(&log).contains("seed failed: missing .env.local"));
    assert!(!output.exists());
    assert_eq!(read(&marker)[0], false);
    assert_eq!(log.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    put(t.ws.join("allow"), "");
    assert_eq!(t.ok(&t.home, &retry)["confirmed"], true);
    assert_eq!(text(&output), format!("APP_PORT={port}\n"));
    assert_eq!(read(&marker)[0], true);
    assert_eq!(text(&env), allocation);
    let live = t.state.join("live");
    fs::remove_file(&output).unwrap();
    t.error(&t.home, &retry, ".env.local");
    assert!(live.exists(), "missing output stopped the worker");
    put(&output, format!("APP_PORT={port}\n"));
    let original = text(&declaration);
    put(&declaration, original.replace("prepare.sh", "other.sh"));
    assert_eq!(t.ok(&t.home, &retry)["confirmed"], true);
    put(
        &declaration,
        original.replace(
            &format!("APP_PORT = {}", port - 1),
            &format!("APP_PORT = {port}"),
        ),
    );
    t.error(&t.home, &retry, "differs from declaration");
    assert!(live.exists(), "changed port stopped the worker");
    put(&declaration, original.replace("max = 1", "max = 2"));
    assert_eq!(t.ok(&t.home, &retry)["confirmed"], true);
    fs::rename(&marker, data.join("saved")).unwrap();
    symlink("saved", &marker).unwrap();
    t.error(&t.home, &retry, "invalid slot preparation record");
    assert!(live.exists(), "linked record stopped the worker");
    fs::remove_file(marker).unwrap();
    t.error(&t.home, &retry, "ikarus slot up");
    assert!(live.exists(), "legacy slot stopped the worker");
    assert_eq!(text(t.ws.join("attempts")), format!("{port}\n").repeat(3));
    assert_eq!(
        t.ok(&t.home, &[&up[..], &["--redispatch"]].concat())["confirmed"],
        true
    );
}

#[test]
fn installed_plot_queries() {
    let mut t = World::new("slopmeister-inspect");
    let overlay = t.root.join("overlay");
    put(
        overlay.join("plots/slopmeister/plot.toml"),
        PLOT.replace("none = true", "max = 2\n[slots.ports]\nAPP_PORT = 4100"),
    );
    let config = t.home.join(".config/slop");
    private_dir(&config);
    symlink(&overlay, config.join("overlay")).unwrap();
    let show = ["plots", "show", "--slots", "slopmeister"];
    assert!(
        t.ok(&t.home, &show)
            .as_str()
            .unwrap()
            .contains("port\tAPP_PORT\t4100")
    );
    let status = t.ok(&t.home, &["slot", "status"]);
    let inventory = status.as_str().unwrap();
    assert!(inventory.contains("slot 2: APP_PORT=4102") && inventory.contains("example-app:"));
    fs::rename(overlay.join("plots"), overlay.join("other")).unwrap();
    symlink("other", overlay.join("plots")).unwrap();
    t.error(&t.home, &["slot", "status"], "overlay/plots");
    for (source, base) in [("assets/plots", 4200), ("plots", 4300), ("custom", 4400)] {
        let dir = t.home.join(source);
        put(
            dir.join("slopmeister/plot.toml"),
            PLOT.replace("none = true", &format!("[slots.ports]\nAPP_PORT = {base}")),
        );
        if source == "custom" {
            t.env.insert("PLOT_DECLARATIONS", path(&dir).into());
        }
        assert!(
            t.ok(&t.home, &show)
                .as_str()
                .unwrap()
                .contains(&format!("port\tAPP_PORT\t{base}"))
        );
        assert!(
            t.ok(&t.home, &["slot", "status"])
                .as_str()
                .unwrap()
                .contains(&format!("slot 1: APP_PORT={}", base + 1))
        );
    }
}

#[test]
fn codex_sessions_link_accepts_only_an_owned_store() {
    let t = World::new("slopmeister-linked");
    let store = t.home.join("store");
    private_dir(&store);
    symlink(&store, t.root.join("codex/sessions")).unwrap();
    let reply = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
}

#[test]
fn remote_directory_reports_confirmed_delivery() {
    for json in [true, false] {
        let name = "slopmeister-folder";
        let mut t = World::new(name);
        let ws = t.root.join("sessions").join(name);
        t.env.insert("TEST_WS", path(&ws).into());
        let sender = t.root.join("sender");
        put(sender.join(".ssh/slopmeister-remote.conf"), "Host sample\n");
        let config = t.home.join(".config/slop");
        put(config.join("host"), "sample");
        put(
            config.join("hosts.json"),
            r#"{"agent_hosts":{"hosts":{"sample":{}}}}"#,
        );
        put(config.join("config.toml"), "[features]\norca=true\n");
        executable(
            t.home.join(".local/bin/ssh"),
            r#"#!/bin/sh
for last do :; done
printf '%s\n' "$last" >>"$HOME/requests"
export HOME="$TEST_REMOTE_HOME"
exec "$TEST_SLOP" remote-stdio
"#,
        );
        let mut command = t.cmd(&t.home, SLOP);
        command
            .env("HOME", &sender)
            .env("TEST_REMOTE_HOME", &t.home);
        if json {
            command.arg("--json");
        }
        let input = t.root.join("kickoff");
        put(&input, t.kickoff);
        let output = command
            .args([
                "launch",
                "slopmeister",
                name,
                "--directory",
                "--host",
                "sample",
                "--remote-binary",
                "/scratch/test/slop",
                "--tool",
                "codex",
                "--model",
                "fixture-model",
                "--confirm-timeout",
                "3",
            ])
            .stdin(fs::File::open(input).unwrap())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            text(sender.join("requests")),
            "/scratch/test/slop remote-stdio\n".repeat(2)
        );
        let line = String::from_utf8(output.stdout).unwrap();
        if json {
            let reply: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(reply["result"]["confirmed"], true);
            assert_eq!(reply["result"]["workspace"], json!(ws));
        } else {
            assert!(line.starts_with("plot-session: delivered "), "{line}");
            assert_eq!(line.lines().count(), 1);
            assert!(
                line.contains(path(&ws))
                    && line.contains("orca_session")
                    && line.contains("rollout-")
            );
        }
    }
}

#[test]
fn remote_binary_is_only_a_path_for_the_sender() {
    let t = World::new("slopmeister-remote");
    for path in [
        "slop",
        "/a/../slop",
        "/a;whoami/slop",
        "/a b/slop",
        "/tmp/other",
    ] {
        t.error(
            &t.home,
            &[
                "launch",
                "slopmeister",
                "slopmeister-remote",
                "--directory",
                "--host",
                "sample",
                "--remote-binary",
                path,
            ],
            "invalid --remote-binary",
        );
    }
    t.error(
        &t.home,
        &[
            "launch",
            "slopmeister",
            "slopmeister-remote",
            "--directory",
            "--remote-binary",
            "/scratch/slop",
        ],
        "invalid --remote-binary",
    );
}

fn setup_agy_home(t: &mut World) {
    t.env.insert("TEST_TOOL", "agy".into());
    executable(
        t.tools.join("agy"),
        format!("#!/bin/sh\nexec node \"{ROOT}/fixtures/session/client.cjs\" \"$@\"\n"),
    );
    let paths = slop_core::api::paths::Paths::new(&t.home).unwrap();
    let digest = slop_core::api::release::Digest::try_from("0".repeat(64)).unwrap();
    let dist = slop_setup::api::workspace_tree(&paths, &digest).unwrap();
    for file in ["agy/settings.json", "codex/config.toml"] {
        put(t.home.join("dist").join(file), text(dist.join(file)));
    }
    let installed_bin = paths.data().join("current/slop");
    fs::set_permissions(&installed_bin, fs::Permissions::from_mode(0o755)).unwrap();
    symlink("../share/slop/current/slop", t.home.join(".local/bin/slop")).unwrap();
    t.ok(&t.home, &["install"]);
}

fn setup_service_action_plot(t: &World) {
    let overlay = t.home.join(".config/slop/overlay");
    put(
        overlay.join("plots/slopmeister/plot.toml"),
        PLOT.replace("shipping = \"allow\"", "shipping = \"deny\"")
            .replace("[target]\n", "[target]\nservice_actions = [\"asc-read\"]\n"),
    );
    put(
        t.home.join("private/token"),
        "OP_SERVICE_ACCOUNT_TOKEN=ops_synthetic\n",
    );
    fs::set_permissions(t.home.join("private"), fs::Permissions::from_mode(0o700)).unwrap();
    let profile = json!({
        "plot": "slopmeister",
        "action": "asc-read",
        "account_id": "a".repeat(26),
        "vault_id": "b".repeat(26),
        "vault_name": "Example",
        "token_file": t.home.join("private/token"),
        "app_id": "1",
        "issuer_ref": "op://Example/App/issuer",
        "key_ref": "op://Example/App/key",
        "key_id_ref": "op://Example/App/id"
    });
    put(
        t.home
            .join(".config/slopmeister/access/slopmeister/asc-read.json"),
        profile.to_string(),
    );
    put(
        t.home.join(".config/slop/config.toml"),
        "[features]\nonepassword = true\nservice_actions = true\n",
    );
}

#[test]
fn agy_keeps_plot_service_actions() {
    let mut t = World::new("slopmeister-agy-actions");
    setup_agy_home(&mut t);

    // Without plot service_actions, agy preflight omits service_actions_dropped and notice.
    let plain = t.launch(&["--tool", "agy", "--model", "fixture/model", "--preflight"]);
    assert_eq!(plain["ok"], true, "{plain}");
    assert!(
        plain["result"].get("service_actions_dropped").is_none(),
        "{plain}"
    );
    assert!(plain["result"].get("notice").is_none(), "{plain}");

    // Malformed plot service_actions fails closed before workspace creation.
    let overlay = t.home.join(".config/slop/overlay");
    put(
        overlay.join("plots/slopmeister/plot.toml"),
        PLOT.replace("shipping = \"allow\"", "shipping = \"deny\"")
            .replace(
                "[target]\n",
                "[target]\nservice_actions = [\"asc-read\", 1]\n",
            ),
    );
    let malformed = t.launch(&["--tool", "agy", "--model", "fixture/model", "--preflight"]);
    assert!(
        malformed["ok"] == false
            && malformed["error"]
                .as_str()
                .is_some_and(|e| e.contains("service_actions")),
        "{malformed}"
    );
    assert!(!t.ws.exists());

    setup_service_action_plot(&t);

    // Preflight keeps plot service_actions for agy without dropping them or emitting a drop notice.
    let preflight = t.launch(&["--tool", "agy", "--model", "fixture/model", "--preflight"]);
    assert_eq!(preflight["ok"], true, "{preflight}");
    assert_eq!(preflight["result"]["preflight"], true);
    assert!(
        preflight["result"].get("service_actions_dropped").is_none(),
        "{preflight}"
    );
    assert!(preflight["result"].get("notice").is_none(), "{preflight}");
    assert!(!t.ws.exists());

    // Directory sessions on a plot declaring service_actions also keep them without a drop notice.
    let dir_preflight = t.reply(
        &t.home,
        &[
            "launch",
            "slopmeister",
            "slopmeister-agy-dir",
            "--directory",
            "--tool",
            "agy",
            "--model",
            "fixture/model",
            "--confirm-timeout",
            "3",
            "--preflight",
        ],
    );
    assert_eq!(dir_preflight["ok"], true, "{dir_preflight}");
    assert_eq!(dir_preflight["result"]["preflight"], true);
    assert!(
        dir_preflight["result"]
            .get("service_actions_dropped")
            .is_none(),
        "{dir_preflight}"
    );
    assert!(
        dir_preflight["result"].get("notice").is_none(),
        "{dir_preflight}"
    );

    // OpenCode keeps its refusal on the same plot, naming issue #286 and docs/opencode.md.
    executable(t.tools.join("opencode"), "#!/bin/sh\nexit 0\n");
    let opencode = t.launch(&[
        "--tool",
        "opencode",
        "--model",
        "fixture/model",
        "--preflight",
    ]);
    assert!(
        opencode["ok"] == false
            && opencode["error"]
                .as_str()
                .is_some_and(|e| e.contains("issue #286") && e.contains("docs/opencode.md")),
        "{opencode}"
    );

    // Proof owner still refuses for agy.
    let proof_refused = t.launch(&[
        "--tool",
        "agy",
        "--model",
        "fixture/model",
        "--proof-for",
        "slopmeister-owner",
        "--preflight",
    ]);
    assert!(
        proof_refused["ok"] == false
            && proof_refused["error"]
                .as_str()
                .is_some_and(|e| e.contains("--proof-for excludes --tool agy")),
        "{proof_refused}"
    );

    // Ask-first still refuses for agy on plots with service actions.
    put(
        t.home.join(".config/slop/config.toml"),
        "[features]\nonepassword = true\nservice_actions = true\n[permissions]\nmode = \"ask-first\"\n",
    );
    let ask_first = t.launch(&["--tool", "agy", "--model", "fixture/model", "--preflight"]);
    assert!(
        ask_first["ok"] == false
            && ask_first["error"]
                .as_str()
                .is_some_and(|e| e.contains("agy worker cannot honor ask-first")),
        "{ask_first}"
    );
    put(
        t.home.join(".config/slop/config.toml"),
        "[features]\nonepassword = true\nservice_actions = true\n",
    );

    // Full agy launch keeps service_actions, writes 0400 configs, and passes verify, redispatch, and repository add.
    let launched = t.launch(&["--tool", "agy", "--model", "fixture/model"]);
    assert_eq!(launched["ok"], true, "{launched}");
    assert_eq!(launched["result"]["confirmed"], true);
    assert!(
        launched["result"].get("service_actions_dropped").is_none(),
        "{launched}"
    );
    assert!(launched["result"].get("notice").is_none(), "{launched}");
    let saved = read(t.config(&t.ws).join("state.json"));
    assert_eq!(saved["service_actions"], json!(["asc-read"]));
    for rel in [
        ".agents/agy-settings.json",
        ".agents/service-actions/agy/asc-read/config.json",
    ] {
        let p = t.ws.join(rel);
        assert!(p.is_file(), "missing {rel}");
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o400);
    }
    t.ok(
        &t.home,
        &["workspace", "check", "--verify-only", path(&t.ws)],
    );

    // Redispatch preflight and confirmed redispatch without --tool restore agy and keep service_actions.
    let redispatch = t.launch(&["--redispatch", "--preflight"]);
    assert_eq!(redispatch["ok"], true, "{redispatch}");
    assert!(
        redispatch["result"]
            .get("service_actions_dropped")
            .is_none(),
        "{redispatch}"
    );
    assert!(redispatch["result"].get("notice").is_none(), "{redispatch}");
    fs::remove_file(
        t.home
            .join(".gemini/antigravity-cli/conversation_summaries.db"),
    )
    .unwrap();
    let redispatched = t.launch(&["--redispatch"]);
    assert_eq!(redispatched["ok"], true, "{redispatched}");
    assert_eq!(redispatched["result"]["confirmed"], true);
    assert!(
        redispatched["result"]
            .get("service_actions_dropped")
            .is_none(),
        "{redispatched}"
    );
    assert!(
        redispatched["result"].get("notice").is_none(),
        "{redispatched}"
    );

    // Companion repository add preserves plot service_actions and writes 0400 agy action config.
    let companion = t.target("companion");
    t.ok(
        &t.home,
        &[
            "workspace",
            "repository",
            "add",
            "--workspace",
            path(&t.ws),
            "--repo",
            path(&companion),
        ],
    );
    let comp_ws = t.ws.join(".slopmeister-repos/companion");
    let comp_saved = read(t.config(&comp_ws).join("state.json"));
    assert_eq!(comp_saved["service_actions"], json!(["asc-read"]));
    let comp_cfg = comp_ws.join(".agents/service-actions/agy/asc-read/config.json");
    assert!(comp_cfg.is_file(), "missing companion agy action config");
    assert_eq!(
        comp_cfg.metadata().unwrap().permissions().mode() & 0o777,
        0o400
    );

    // Claude and Codex on the same plot keep service_actions unchanged and emit no agy action files.
    for tool in ["claude", "codex"] {
        let mut native = World::new(&format!("slopmeister-{tool}-actions"));
        setup_service_action_plot(&native);
        private_dir(&native.root.join("claude/projects"));
        native.env.insert("TEST_TOOL", tool.into());
        let reply = native.launch(&["--tool", tool, "--model", "fixture-model"]);
        assert_eq!(reply["ok"], true, "{tool}: {reply}");
        assert_eq!(reply["result"]["confirmed"], true, "{tool}: {reply}");
        assert!(
            reply["result"].get("service_actions_dropped").is_none(),
            "{tool}: {reply}"
        );
        assert!(reply["result"].get("notice").is_none(), "{tool}: {reply}");
        let state = read(native.config(&native.ws).join("state.json"));
        assert_eq!(state["service_actions"], json!(["asc-read"]), "{tool}");
        for dir in [".claude", ".codex"] {
            let cfg = native
                .ws
                .join(format!("{dir}/service-actions/asc-read/config.json"));
            assert!(cfg.is_file(), "{tool} missing {cfg:?}");
            assert_eq!(
                cfg.metadata().unwrap().permissions().mode() & 0o777,
                0o400,
                "{tool} mode for {cfg:?}"
            );
        }
        assert!(!native.ws.join(".agents/service-actions").exists());
        assert!(!native.ws.join(".agents/plugins").exists());
    }
}

// agy starts another model without a word when the requested one is gone.
#[test]
fn agy_model_mismatch_names_both_models() {
    let mut t = World::new("slopmeister-agy-model");
    setup_service_action_plot(&t);
    setup_agy_home(&mut t);
    let reply = t.launch(&["--tool", "agy", "--model", "fixture/gone"]);
    assert_eq!(reply["ok"], false, "{reply}");
    let error = reply["error"].as_str().unwrap();
    for part in ["requested \"fixture/gone\"", "runs \"fixture/model\""] {
        assert!(error.contains(part), "{part}: {error}");
    }
}

#[test]
fn slot_up_skips_stray_worktree_file_and_waits_for_compose_services() {
    let run_case = |suffix: &str, mode: &str| {
        let name = format!("slopmeister-{suffix}");
        let mut t = World::new(&name);
        let slots = t.home.join("slots");
        t.env.insert("SLOT_STATE_DIR", path(&slots).into());
        let base = free_ports();
        put(
            t.home
                .join(".config/slop/overlay/plots/slopmeister/plot.toml"),
            PLOT.replace(
                "none = true",
                &format!("max = 2\ncompose = 'stack.yml'\n[slots.ports]\nDB_PORT = {base}"),
            ),
        );
        put(
            t.repo.join("stack.yml"),
            "services:\n  db: {}\n  init: {}\n",
        );
        t.git(&t.repo, &["add", "stack.yml"]);
        t.git(&t.repo, &["commit", "-m", "Add compose fixture"]);

        // Plant a stray regular file alongside an existing valid slot workspace.
        let worktrees = t.repo.join(".worktrees");
        fs::create_dir_all(worktrees.join("slopmeister-existing")).unwrap();
        put(worktrees.join(".DS_Store"), "stray");
        put(
            worktrees.join("slopmeister-existing/.slot.env"),
            "SLOT=2\nSLOT_NAME=slopmeister-existing\nSLOT_TARGET=slopmeister\n",
        );

        let log = t.home.join("docker.log");
        let polls = t.home.join("ps.count");
        t.env.insert("DOCKER_CASE", mode.into());
        t.env.insert("DOCKER_LOG", path(&log).into());
        t.env.insert("DOCKER_POLLS", path(&polls).into());
        executable(
            t.tools.join("docker"),
            r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$DOCKER_LOG"
case " $* " in
    *" --wait "*|*" --wait-timeout "*)
        echo "unexpected --wait flag" >&2
        exit 99
        ;;
esac
case "$*" in
    *"config --format json"*)
        case "$DOCKER_CASE" in
            missing-replicated)
                printf '{"services":{"db":{},"worker":{"deploy":{"replicas":1}},"opt_zero":{"deploy":{"replicas":0}}}}\n'
                ;;
            *)
                printf '{"services":{"db":{},"init":{},"opt_deploy":{"deploy":{"replicas":0}},"opt_scale":{"scale":0}}}\n'
                ;;
        esac
        ;;
    *" ps "*)
        n=0
        if test -f "$DOCKER_POLLS"; then
            n=$(cat "$DOCKER_POLLS")
        fi
        n=$((n + 1))
        printf '%s' "$n" > "$DOCKER_POLLS"
        case "$DOCKER_CASE" in
            ok-oneshot)
                if [ "$n" -eq 1 ]; then
                    printf '{"Service":"db","State":"running","Health":"starting","Labels":"com.docker.compose.oneoff=False"}\n{"Service":"init","State":"exited","ExitCode":0,"Labels":"com.docker.compose.oneoff=False"}\n{"Service":"db","State":"exited","ExitCode":1,"Labels":"com.docker.compose.project=s1,com.docker.compose.oneoff=True"}\n'
                else
                    # More than 64 KiB of ended manual runs.
                    awk 'BEGIN { for (i = 0; i < 900; i++) print "{\"Service\":\"db\",\"State\":\"exited\",\"ExitCode\":1,\"Labels\":\"com.docker.compose.oneoff=True\"}" }'
                    printf '{"Service":"db","State":"running","Health":"healthy","Labels":"com.docker.compose.oneoff=False"}\n{"Service":"init","State":"exited","ExitCode":0,"Labels":"com.docker.compose.oneoff=False"}\n{"Service":"db","State":"exited","ExitCode":1,"Labels":"com.docker.compose.project=s1,com.docker.compose.oneoff=True"}\n'
                fi
                ;;
            missing-replicated)
                printf '{"Service":"db","State":"running","Health":"healthy","Labels":"com.docker.compose.oneoff=False"}\n'
                ;;
            exit-one)
                printf '{"Service":"db","State":"running","Health":"healthy","Labels":"com.docker.compose.oneoff=False"}\n{"Service":"init","State":"exited","ExitCode":1,"Labels":"com.docker.compose.oneoff=False"}\n'
                ;;
            unhealthy)
                printf '{"Service":"db","State":"running","Health":"unhealthy","Labels":"com.docker.compose.oneoff=False"}\n{"Service":"init","State":"exited","ExitCode":0,"Labels":"com.docker.compose.oneoff=False"}\n'
                ;;
        esac
        ;;
esac
"#,
        );
        (t, name, log, polls)
    };

    // Case 1: stray file skipped in status + slot up, one-shot exit 0 with db starting -> healthy passes.
    let (mut t, name, log, polls) = run_case("oneshot0", "ok-oneshot");
    let status = t.ok(&t.home, &["slot", "status", path(&t.repo)]);
    assert_eq!(
        status.as_str().unwrap(),
        "slopmeister slot 2: slopmeister-existing"
    );
    let up = [
        "slot",
        "up",
        path(&t.repo),
        "slopmeister",
        &name,
        "--tool",
        "codex",
        "--model",
        "fixture-model",
        "--confirm-timeout",
        "3",
    ];
    let ok = t.ok(&t.home, &up);
    assert_eq!(ok["confirmed"], true, "{ok}");
    let calls = text(&log);
    let up_calls: Vec<_> = calls.lines().filter(|l| l.contains(" up ")).collect();
    assert_eq!(up_calls.len(), 1, "{calls}");
    assert!(up_calls[0].ends_with(" up -d"), "{calls}");
    assert!(calls.contains("config --format json"), "{calls}");
    assert!(calls.contains("ps --all --format json"), "{calls}");
    assert!(text(&polls).parse::<usize>().unwrap() >= 2);

    // Redispatch preflight (outputs()) also accepts zero-replica services and ignores failed manual
    // `docker compose run` one-off containers, while rejecting a missing replicated service.
    let repo_arg = t.repo.to_string_lossy().into_owned();
    let preflight = [
        "launch",
        &repo_arg,
        "slopmeister",
        &name,
        "--redispatch",
        "--preflight",
    ];
    let ready = t.ok(&t.home, &preflight);
    assert_eq!(ready["preflight"], true, "{ready}");
    t.env.insert("DOCKER_CASE", "missing-replicated".into());
    t.error(
        &t.home,
        &preflight,
        "Compose service worker missing or unhealthy",
    );

    // Symlink in .worktrees pointing to a folder with a valid .slot.env is still refused.
    let target = t.root.join("linked-slot");
    fs::create_dir_all(&target).unwrap();
    put(
        target.join(".slot.env"),
        "SLOT=1\nSLOT_NAME=slopmeister-linked\nSLOT_TARGET=slopmeister\n",
    );
    symlink(&target, t.repo.join(".worktrees/slopmeister-linked")).unwrap();
    t.error(
        &t.home,
        &["slot", "status", path(&t.repo)],
        "unsafe slot workspace",
    );

    // Case 2: one-shot service exiting 1 fails fast during slot preparation.
    let (t, name, log, _) = run_case("oneshot1", "exit-one");
    let started = std::time::Instant::now();
    let reply = t.error(
        &t.home,
        &[
            "slot",
            "up",
            path(&t.repo),
            "slopmeister",
            &name,
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--confirm-timeout",
            "3",
        ],
        "Compose service init exited 1",
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "expected fast failure, took {:?}: {reply}",
        started.elapsed()
    );
    assert!(!t.state.join("live").exists());
    assert_eq!(
        read(t.home.join("slots/slopmeister-slot1/prepared.json"))[0],
        false
    );
    let calls = text(&log);
    assert_eq!(calls.lines().filter(|l| l.contains(" up ")).count(), 1);

    // Case 3: unhealthy service fails fast during slot preparation.
    let (t, name, log, _) = run_case("unhealthy", "unhealthy");
    let started = std::time::Instant::now();
    let reply = t.error(
        &t.home,
        &[
            "slot",
            "up",
            path(&t.repo),
            "slopmeister",
            &name,
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--confirm-timeout",
            "3",
        ],
        "Compose service db unhealthy",
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "expected fast failure, took {:?}: {reply}",
        started.elapsed()
    );
    assert!(!t.state.join("live").exists());
    assert_eq!(
        read(t.home.join("slots/slopmeister-slot1/prepared.json"))[0],
        false
    );
    let calls = text(&log);
    assert_eq!(calls.lines().filter(|l| l.contains(" up ")).count(), 1);
}
