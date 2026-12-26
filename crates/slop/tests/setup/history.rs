use super::*;

fn init(t: &Setup, format: &str, branch: &str) {
    t.git(&["init", &format!("--object-format={format}"), "-b", branch]);
    t.git(&["add", "."]);
    t.git(&["commit", "--allow-empty", "-qm", "Start fixture"]);
    let origin = format!("refs/remotes/origin/{branch}");
    t.git(&["update-ref", &origin, "HEAD"]);
    t.check(&["quality"], "origin/HEAD");
    t.git(&["symbolic-ref", "refs/remotes/origin/HEAD", &origin]);
    t.git(&["switch", "-qc", "candidate"]);
}

#[test]
fn outgoing_history_scans_deleted_files_including_hidden_diffs() {
    let t = minimal();
    let pr = t.root.join("body");
    put(&pr, "SYNTHETIC_99\n");
    t.check(&["quality", "--pr-text", pr.to_str().unwrap()], "pr-text:1");
    init(&t, "sha1", "main");
    let file = t.cwd.join("src/skills/prepare/SKILL.md");
    let original = text(&file);
    let changed = original.clone() + "SYNTHETIC_99\n";
    fs::write(&file, &changed).unwrap();
    t.check(
        &["quality"],
        &format!("src/skills/prepare/SKILL.md:{}:", changed.lines().count()),
    );
    fs::write(file, original).unwrap();
    t.ok(&["quality"]);
    put(t.cwd.join(".gitattributes"), "sample.txt -diff\n");
    t.git(&["add", ".gitattributes"]);
    for (name, data) in [
        ("sample.bin", "\0SYNTHETIC_99"),
        ("sample.txt", "SYNTHETIC_99"),
    ] {
        put(t.cwd.join(name), data);
        t.git(&["add", name]);
        t.git(&["commit", "-qm", "Write fixture"]);
        let short = t.git(&["rev-parse", "--short", "HEAD"]);
        t.git(&["rm", "-q", name]);
        t.git(&["commit", "-qm", "Retire fixture"]);
        t.check(&["quality"], &format!("commit:{short}:"));
    }
}

#[test]
fn submodules_pass_without_hiding_a_path_or_a_replaced_file() {
    let t = minimal();
    init(&t, "sha1", "main");
    let scan = ["quality", "--inventory"];
    let add = |path: &str| {
        let entry = format!("160000,{},{path}", "1".repeat(40));
        t.git(&["update-index", "--add", "--cacheinfo", &entry]);
    };
    let module = t.cwd.join("part [a]");
    fs::create_dir(&module).unwrap();
    add("part [a]");
    t.ok(&scan);
    t.git(&["commit", "-qm", "Add part"]);
    t.ok(&["quality"]);
    // The code of a checked out submodule belongs to another repository.
    t.git(&["init", "-q", module.to_str().unwrap()]);
    put(module.join("code"), "SYNTHETIC_99");
    t.ok(&scan);

    let replaced = "tracked file replaced by a directory";
    let nested = t.cwd.join("nested");
    t.git(&["init", "-q", nested.to_str().unwrap()]);
    t.check(&scan, replaced);
    let file = t.cwd.join("models.toml");
    let original = text(&file);
    fs::remove_file(&file).unwrap();
    fs::rename(nested, &file).unwrap();
    t.check(&scan, replaced);
    fs::remove_dir_all(&file).unwrap();
    fs::write(file, original).unwrap();

    // Git leaves an ignored submodule out of a diff, also when its path is in history alone.
    put(
        t.cwd.join(".gitmodules"),
        "[submodule \"a\"]\n path = \"SYNTHETIC\\\n_99\"\n ignore = all\n",
    );
    t.git(&["add", ".gitmodules"]);
    t.ok(&scan);
    add("SYNTHETIC_99");
    t.git(&["commit", "-qm", "Add another"]);
    t.git(&["rm", "-q", "--cached", "SYNTHETIC_99"]);
    t.git(&["commit", "-qm", "Retire it"]);
    t.check(&scan, "private identifier");
}

#[test]
fn replacing_a_bundle_and_its_manifest_is_detected_in_index_and_history() {
    let mut t = Setup::new();
    t.cwd = t.root.join("app");
    fs::create_dir(&t.cwd).unwrap();
    put(t.root.join("patterns"), "SYNTHETIC_99\n");
    init(&t, "sha256", "trunk");
    let dil = t.cwd.join("host/dil");
    fs::create_dir_all(&dil).unwrap();
    for file in ["bloom.js.gz", "build.mjs", "hashes.json"] {
        copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../host/dil")
                .join(file),
            dil.join(file),
        );
    }
    t.git(&["add", "."]);
    t.git(&["commit", "-qm", "Reviewed bundle"]);
    let scan = ["quality", "--inventory"];
    t.ok(&scan);
    let source = dil.join("build.mjs");
    let original = text(&source);
    fs::write(&source, "SYNTHETIC_99").unwrap();
    t.check(&scan, "private identifier");
    fs::write(source, original).unwrap();
    fs::write(dil.join("bloom.js.gz"), "replacement").unwrap();
    let path = dil.join("hashes.json");
    let mut manifest: serde_json::Value = serde_json::from_str(&text(&path)).unwrap();
    manifest["hashes"]["host/dil/bloom.js.gz"] = slop_core::api::hex::sha256("replacement").into();
    fs::write(path, manifest.to_string()).unwrap();
    t.check(&scan, "unreviewed bundle");
    t.git(&["add", "host/dil"]);
    t.git(&["restore", "--worktree", "--source=HEAD", "host/dil"]);
    t.check(&scan, "unreviewed bundle");
    t.git(&["commit", "-qm", "Unreviewed"]);
    t.git(&["commit", "-qam", "Restore"]);
    t.check(&scan, "unreviewed bundle");
}

#[test]
fn doctor_checks_the_effective_git_identity_without_disclosing_it() {
    let mut t = minimal();
    let repo = t.root.join("conditional");
    t.git(&["init", "-q", repo.to_str().unwrap()]);
    t.cwd = repo;
    put(
        t.home.join(".gitconfig"),
        format!(
            "[includeIf \"gitdir:{}/\"]\n path = identity\n",
            t.cwd.display()
        ),
    );
    let signer = t.root.join("fixture");
    let mut keygen = t.cmd("ssh-keygen");
    keygen
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&signer);
    t.run(keygen, "", "");
    let identity = t.home.join("identity");
    let original = format!(
        "[user]\n name = Sample\n email = test@example.invalid\n signingkey = {}.pub\n[gpg]\n format = ssh\n[commit]\n gpgsign = true\n",
        signer.display()
    );
    put(&identity, &original);
    let check = |t: &Setup, identity: &str, signing: &str| {
        let report = t.ok(&["doctor"]);
        assert!(
            !report.contains("test@example.invalid") && !report.contains(signer.to_str().unwrap())
        );
        assert!(
            report.contains(&format!("git:identity: {identity}"))
                && report.contains(&format!("git:signing: {signing}")),
            "{report}"
        );
    };
    check(&t, "ok", "ok");
    let mut commit = t.cmd("git");
    commit.args(["commit", "--allow-empty", "-qm", "Check signer"]);
    t.run(commit, "", "");
    let linked = t.root.join("linked");
    t.git(&[
        "worktree",
        "add",
        "-q",
        "--detach",
        linked.to_str().unwrap(),
    ]);
    t.cwd = linked;
    check(&t, "ok", "ok");
    fs::rename(&signer, t.root.join("retired")).unwrap();
    check(&t, "ok", "problem");
    assert_eq!(text(identity), original);
    let other = t.root.join("unmatched");
    t.git(&["init", "-q", other.to_str().unwrap()]);
    t.cwd = other;
    check(&t, "problem", "ok, optional");
}

#[test]
fn doctor_reports_unsigned_claude_config_and_waits_for_glab() {
    let t = minimal();
    let clients = t.root.join("clients");
    slop_testkit::api::write_program(
        &clients.join("claude"),
        "#!/bin/sh\necho '{\"loggedIn\":false}'\nexit 1\n",
        0o700,
    );
    slop_testkit::api::write_program(
        &clients.join("glab"),
        "#!/bin/sh\nsleep 6\necho 'Logged in to example.test' >&2\n",
        0o700,
    );
    let report = t.ok(&["doctor"]);
    assert!(report.contains("login:glab: ok"), "{report}");
    assert!(report.contains("login:claude: problem, check login (checked ~/.claude)"));
    slop_testkit::api::write_program(
        &clients.join("glab"),
        "#!/bin/sh\n(touch started; sleep 16; touch late) & wait\n",
        0o700,
    );
    let mut command = t.cmd(&t.slop);
    command
        .arg("doctor")
        .env("CLAUDE_CONFIG_DIR", "/private/SENTINEL");
    let report = t.run(command, "", "");
    assert!(report.contains("login:claude: problem, check login (checked CLAUDE_CONFIG_DIR)"));
    assert!(!report.contains("SENTINEL"));
    assert!(report.contains("login:glab: unknown, client timed out"));
    assert!(t.cwd.join("started").is_file());
    // A surviving descendant would write this just after the 15-second deadline.
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert!(!t.cwd.join("late").exists());
}

#[test]
fn doctor_names_missing_gate_tools_and_detects_bsd_tar() {
    let t = minimal();
    let tools = t.root.join("clients");
    let check = || {
        let mut cmd = t.cmd(&t.slop);
        cmd.arg("doctor").env("PATH", &tools);
        t.run(cmd, "", "")
    };
    let tar = tools.join("tar");
    slop_testkit::api::write_program(&tar, "#!/bin/sh\necho bsdtar\n", 0o700);
    let report = check();
    for tool in ["GNU tar", "flock", "cargo", "rustc", "npm", "node"] {
        assert!(
            report.contains(&format!("gate:{tool}: missing")),
            "{report}"
        );
    }
    slop_testkit::api::write_program(&tar, "#!/bin/sh\necho 'tar (GNU tar) 1.35'\n", 0o700);
    symlink("/usr/bin/true", tools.join("flock")).unwrap();
    let report = check();
    assert!(
        report.contains("gate:GNU tar: ok") && report.contains("gate:flock: ok"),
        "{report}"
    );
}

#[test]
fn doctor_checks_the_history_copy_that_the_job_writes() {
    let t = minimal();
    put(
        t.home.join(".gitconfig"),
        "[user]\n name = Tester\n email = test@example.test\n",
    );
    let configure = |extra: &str| {
        let config = t.home.join(".config/slop/config.toml");
        let paths = "[paths]\ncellar='~/vault'\ncellar_git='~/.vault-git/obsidian.git'\n";
        put(&config, format!("{paths}{extra}"));
        mode(config, 0o600);
    };
    let history = || {
        let report = t.ok(&["doctor"]);
        let rows = report.lines().filter(|row| row.contains("-history: "));
        rows.collect::<Vec<_>>().join("\n")
    };
    let sweep = ["cellar", "sweep"];
    let unset = "mainframe-history: problem, no copy outside this disk, set paths.bundle";
    configure("");
    assert_eq!(t.ok(&["cellar", "init"]), "mainframe ready\n");
    assert_eq!(
        text(t.home.join("vault/_system/README.md")),
        "# Mainframe\n"
    );
    t.ok(&sweep);
    assert_eq!(history(), unset);

    configure("bundle='~/synced/one.bundle'\n");
    put(t.home.join("vault/new.md"), "newest");
    t.ok(&sweep);
    assert_eq!(history(), "mainframe-history: ok");
    let copy = t.home.join("synced/one.bundle");
    let clone = t.root.join("clone");
    let clone = clone.to_str().unwrap();
    t.git(&["clone", "-q", copy.to_str().unwrap(), clone]);
    assert_eq!(text(t.root.join("clone/new.md")), "newest");
    let dir = t.home.join(".vault-git/obsidian.git");
    assert_eq!(
        t.git(&["-C", clone, "rev-parse", "HEAD"]),
        t.git(&["--git-dir", dir.to_str().unwrap(), "rev-parse", "HEAD"])
    );

    // An unrelated history in the target must survive the job.
    t.git(&["-C", clone, "switch", "-q", "--orphan", "other"]);
    t.git(&["-C", clone, "commit", "-q", "--allow-empty", "-m", "Other"]);
    fs::remove_file(&copy).unwrap();
    t.git(&[
        "-C",
        clone,
        "bundle",
        "create",
        "-q",
        copy.to_str().unwrap(),
        "other",
    ]);
    let foreign = fs::read(&copy).unwrap();
    fs::File::open(&copy)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    t.check(&sweep, "older history kept");
    assert_eq!(fs::read(&copy).unwrap(), foreign);
    assert_eq!(
        history(),
        "mainframe-history: problem, missing or stale mainframe bundle"
    );

    // Only macOS places the copy in the synced folder by itself in Drive mode.
    configure("documents='~/documents'\n[cellar]\nsync='drive'\nalias='sample'\n");
    fs::create_dir(t.home.join("documents")).unwrap();
    t.ok(&sweep);
    let mac = cfg!(target_os = "macos");
    assert_eq!(history(), if mac { "mainframe-history: ok" } else { unset });
}

#[test]
fn doctor_separates_unused_features_from_broken_ones() {
    let mut t = minimal();
    t.release();
    let ask = |vault: Option<&str>| {
        let mut cmd = t.cmd(&t.slop);
        cmd.arg("doctor").env("PATH", t.root.join("clients"));
        if let Some(vault) = vault {
            cmd.env("SLOPMEISTER_VAULT", vault);
        }
        t.run(cmd, "", "")
    };
    let report = || ask(None);
    let apt = t.root.join("clients/apt-get");
    put(&apt, "#!/bin/sh\n");
    mode(&apt, 0o755);
    let fresh = report();
    for row in ["tool:op: optional", "mainframe: ok, not configured"] {
        assert!(fresh.contains(row), "{fresh}");
    }
    assert!(!fresh.contains("service-actions: problem"), "{fresh}");
    assert!(
        fresh.lines().any(|row| {
            row.starts_with("tool:jq: problem, install this tool: ") && row.contains("install jq")
        }),
        "{fresh}"
    );
    assert!(ask(Some("/gone")).contains("mainframe: problem, check paths.cellar"));
    fs::remove_file(apt).unwrap();
    if cfg!(target_os = "linux") {
        assert!(report().contains("tool:jq: problem, install this tool: use your package manager"));
    }

    fs::create_dir_all(t.home.join(".config/slopmeister/access")).unwrap();
    fs::create_dir_all(t.home.join(".slopmeister")).unwrap();
    symlink("gone", t.home.join(".slopmeister/vault")).unwrap();
    // The hooks call ~/.local/bin/slop, so a stored release alone is not enough.
    put(t.home.join(".local/share/slop/current/slop"), "");
    let _ = fs::remove_file(t.home.join(".local/bin/slop"));
    symlink(&t.slop, t.root.join("clients/op")).unwrap();
    let node = t.root.join("clients/node");
    let _ = fs::remove_file(&node);
    put(&node, "#!/bin/sh\necho v18.19.1\n");
    mode(&node, 0o755);
    let broken = report();
    for row in [
        "tool:op: problem",
        "mainframe: problem, check paths.cellar",
        "checkout: problem",
        "tool:node: problem, install this tool: ",
    ] {
        assert!(broken.contains(row), "{broken}");
    }
}
