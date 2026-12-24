use super::*;

fn bot_overlay(home: &Path, manifest: &Path) {
    let cfg = home.join(".config/slop");
    put(cfg.join("host"), "sample");
    let overlay = cfg.join("overlay");
    put(
        manifest,
        r#"version = 1
global = "rules.md"
shared = "common.md"
[[bots]]
name = "Example"
host = "sample"
role = "plot"
plots = ["slopmeister"]
skills = ["sample"]
tool = "codex"
model = "default"
job = "job.md"
"#,
    );
    put(overlay.join("rules.md"), "Private {{TOOL}}");
    put(overlay.join("common.md"), "Shared");
    put(overlay.join("job.md"), "Private job");
}

/// The whole reply of a rollback on a host that never launched. Without records no release goes.
fn restored(t: &Setup) -> String {
    let refs = t.home.join(".local/state/slop/launch-refs");
    format!("restored previous release; kept all releases: no launch records in {refs:?}")
}

#[test]
fn private_render_install_and_launch_share_overlay_inputs() {
    let mut t = Setup::new();
    let root = &t.root;
    let home = &t.home;
    let stage = root.join("stage");
    t.cwd = stage.clone();
    let overlay = home.join(".config/slop/overlay");
    let manifest = overlay.join("slop/bots.toml");
    bot_overlay(home, &manifest);
    let skill = overlay.join("skills/sample/SKILL.md");
    put(
        &skill,
        "---\nname: sample\ndescription: sample\n---\nPrivate skill",
    );
    put(overlay.join("plots/slopmeister/target.md"), "Private plot");
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let policy = text(assets.join("permissions.toml"));
    put(
        overlay.join("permissions.toml"),
        policy.replace(
            r#""glab auth", "glab config""#,
            r#""glab auth", "glab config", "fixture blocked""#,
        ),
    );
    fs::create_dir(&stage).unwrap();
    mode(&stage, 0o700);
    copy(assets.join("plots"), stage.join("plots"));
    copy(assets.join("home"), stage.join("plots/home"));
    fs::create_dir(stage.join("src")).unwrap();
    for name in ["skills", "permissions.toml", "claude"] {
        copy(assets.join(name), stage.join("src").join(name));
    }
    let bot = home.join(".orca/bots/Example");
    put(bot.join("bot.json"), "{}");
    let dist = stage.join("dist");
    let rules = "codex/rules/permissions.rules";
    for linked in [false, true] {
        if linked {
            fs::rename(&overlay, root.join("checkout")).unwrap();
            symlink(root.join("checkout"), &overlay).unwrap();
            fs::rename(&manifest, overlay.join("bots.toml")).unwrap();
        }
        mode(&overlay, 0o770);
        t.check(&["render"], "unsafe overlay root");
        t.check(&["install", "--diff"], "unsafe overlay root");
        mode(&overlay, 0o700);
        t.ok(&["render"]);
        t.ok(&["render", "--check"]);
        assert_eq!(text(dist.join("codex/AGENTS.md")), "Private Codex");
        assert_eq!(text(dist.join("agy/AGENTS.md")), "Private agy");
        assert_eq!(
            text(dist.join("orca/bots/Example/SOUL.md")),
            "Private job\nShared"
        );
        assert!(text(dist.join("codex/plots/slopmeister.md")).contains("Private plot"));
        assert!(text(dist.join("codex/skills/sample/SKILL.md")).contains("Private skill"));
        let rendered = text(dist.join(rules));
        assert!(rendered.contains(r#""fixture", "blocked""#));
        t.ok(&["install", "--diff"]);
        t.ok(&["install"]);
        assert_eq!(text(home.join(".codex/AGENTS.md")), "Private Codex");
        assert_eq!(text(home.join(".gemini/AGENTS.md")), "Private agy");
        let installed = text(home.join(".codex/rules/permissions.rules"));
        let expected = rendered.lines().filter(|line| {
            line.contains("], decision=\"forbidden\",")
                || (line.contains("], decision=\"allow\",")
                    && [
                        r#"prefix_rule(pattern=["slop", "action","#,
                        r#"prefix_rule(pattern=["ikarus", "action","#,
                        r#"prefix_rule(pattern=["az","#,
                        r#"prefix_rule(pattern=["op", "run"]"#,
                    ]
                    .iter()
                    .any(|key| line.starts_with(key)))
        });
        let (allows, denies): (Vec<_>, Vec<_>) =
            expected.partition(|line| line.contains("decision=\"allow\""));
        assert!(
            denies
                .iter()
                .any(|line| line.contains(r#""fixture", "blocked""#))
        );
        let actual: (Vec<_>, Vec<_>) = installed
            .lines()
            .partition(|line| line.contains("decision=\"allow\""));
        assert_eq!(actual, (allows, denies));
        assert_eq!(text(bot.join("SOUL.md")), "Private job\nShared");
        assert_eq!(
            bot.join("skills/sample").canonicalize().unwrap(),
            skill.parent().unwrap().canonicalize().unwrap()
        );
        assert_eq!(text(stage.join("src/permissions.toml")), policy);
    }
    let rules = ".gemini/AGENTS.md";
    put(home.join(rules), "Old rules");
    let preview = t.ok(&["install", "--diff", rules]);
    assert!(preview.contains(rules), "{preview}");
    t.ok(&["install", "--reset", rules]);
    assert_eq!(text(home.join(rules)), "Private agy");
    t.ok(&["install", "--rollback", rules]);
    assert_eq!(text(home.join(rules)), "Old rules");
    fs::rename(&dist, root.join("rendered")).unwrap();
    put(&manifest, "duplicate");
    t.check(&["render"], "two bot manifests");
    t.check(&["install", "--diff"], "two bot manifests");
    fs::create_dir(stage.join(".git")).unwrap();
    t.ok(&["render"]);
    t.ok(&["render", "--check"]);
    assert!(!text(dist.join("codex/AGENTS.md")).contains("Private Codex"));
    assert!(!dist.join("codex/skills/sample").exists());
    fs::remove_file(manifest).unwrap();
    let paths = Paths::new(&root.join("home")).unwrap();
    let release = Digest::try_from("2".repeat(64)).unwrap();
    let launched = slop_setup::api::workspace_tree(&paths, &release).unwrap();
    for file in [
        "codex/AGENTS.md",
        "agy/AGENTS.md",
        "codex/plots/slopmeister.md",
        "codex/skills/sample/SKILL.md",
        "codex/rules/permissions.rules",
        "orca/bots/Example/SOUL.md",
    ] {
        assert_eq!(
            fs::read(launched.join(file)).unwrap(),
            fs::read(root.join("rendered").join(file)).unwrap(),
            "{file}"
        );
    }
}

#[test]
fn a_renamed_skill_answers_to_both_names() {
    let mut t = Setup::new();
    let home = t.home.clone();
    let stage = t.root.join("stage");
    t.cwd = stage.clone();
    let overlay = home.join(".config/slop/overlay");
    let manifest = overlay.join("slop/bots.toml");
    bot_overlay(&home, &manifest);
    let roster = text(&manifest);
    let list = |skills: &str| put(&manifest, roster.replace(r#"["sample"]"#, skills));
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    fs::create_dir(&stage).unwrap();
    mode(&stage, 0o700);
    copy(assets.join("plots"), stage.join("plots"));
    copy(assets.join("home"), stage.join("plots/home"));
    fs::create_dir(stage.join("src")).unwrap();
    for name in ["skills", "permissions.toml", "claude"] {
        copy(assets.join(name), stage.join("src").join(name));
    }
    mode(&overlay, 0o700);
    let bot = home.join(".orca/bots/Example");
    put(bot.join("bot.json"), "{}");
    let dist = stage.join("dist");
    let links = || {
        let mut names: Vec<_> = fs::read_dir(bot.join("skills"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    for skills in [
        r#"["plot-session"]"#,
        r#"["launch-agent"]"#,
        r#"["plot-session", "launch-agent"]"#,
    ] {
        list(skills);
        t.ok(&["render"]);
        t.ok(&["install"]);
        assert_eq!(links(), ["launch-agent"], "{skills}");
        assert!(bot.join("skills/launch-agent/dispatcher.md").is_file());
    }
    list(r#"["warp"]"#);
    t.check(&["render"], "unknown skill");

    // Claude reads the older name in the header. Codex gets it as a hidden second skill.
    list(r#"["dock"]"#);
    t.ok(&["render"]);
    let head = |file: &str| text(dist.join(file));
    assert!(head("claude/skills/dock/SKILL.md").contains("\nname: harvest\n"));
    assert!(!dist.join("claude/skills/harvest").exists());
    assert!(head("codex/skills/dock/SKILL.md").contains("\nname: dock\n"));
    assert!(head("codex/skills/harvest/SKILL.md").contains("(../dock/SKILL.md)"));
    assert!(
        head("codex/skills/harvest/agents/openai.yaml")
            .contains("allow_implicit_invocation: false")
    );
    assert!(head("manifest.tsv").contains("alias\tharvest\tshared\n"));

    // A private version and its links under the older folder names go on.
    let private =
        "---\nname: other\ndescription: Close it.\n---\n\n[Plan](../sow/SKILL.md) our way.\n";
    put(overlay.join("skills/harvest/SKILL.md"), private);
    t.ok(&["render"]);
    let expected = "---\nname: harvest\ndescription: Close it.\n---\n\n[Plan](../flight-plan/SKILL.md) our way.\n";
    assert_eq!(head("claude/skills/dock/SKILL.md"), expected);
    assert!(head("codex/skills/dock/SKILL.md").contains("our way."));
    assert!(
        dist.join("codex/skills/harvest/agents/openai.yaml")
            .is_file()
    );
    put(
        overlay.join("job.md"),
        "Read [it](./skills/harvest/SKILL.md).\n",
    );
    t.ok(&["install"]);
    assert_eq!(links(), ["dock"]);
    assert!(text(bot.join("SOUL.md")).contains("(./skills/dock/SKILL.md)"));
    assert_eq!(text(bot.join("skills/dock/SKILL.md")), private);
    // Metadata that names the older word does not hide the present one from Codex.
    let meta = overlay.join("skills/harvest/skill.meta.yaml");
    put(&meta, "codex_name: harvest\n");
    t.ok(&["render"]);
    assert!(head("codex/skills/dock/SKILL.md").contains("\nname: dock\n"));
    put(&meta, "codex_name: archive-note\n");
    t.ok(&["render"]);
    assert!(head("codex/skills/dock/SKILL.md").contains("\nname: archive-note\n"));
    fs::remove_file(meta).unwrap();
    put(overlay.join("skills/dock/SKILL.md"), private);
    let twice = "dock and harvest are two names of one skill, keep one folder";
    t.check(&["render"], twice);
    // An install from a checkout takes the rendered folder and reads the private one itself.
    t.check(&["install"], twice);
    list(r#"["launch-agent"]"#);
    t.check(&["install"], twice);
    // Also before Orca has the bot.
    fs::remove_dir_all(&bot).unwrap();
    t.check(&["install"], twice);
}

#[test]
fn installed_settings_bring_their_notes_hook_without_bots() {
    let mut t = Setup::new();
    t.release();
    let own = t.home.join(".claude/settings.json");
    put(&own, "{}");
    mode(&own, 0o664);
    let preview = t.ok(&["install", "--diff", ".claude/settings.json"]);
    assert!(preview.contains("chmod go-w on .claude/settings.json"));
    fs::remove_file(own).unwrap();
    t.ok(&["install"]);
    let settings = text(t.home.join(".claude/settings.json"));
    assert!(settings.contains("~/.claude/notes-after-compaction.sh"));
    assert!(t.home.join(".claude/notes-after-compaction.sh").is_file());
    assert!(!t.home.join(".claude/bot-housekeeping-hook.sh").exists());
    assert_eq!(t.ok(&["install", "--diff"]).trim(), "no changes");
    t.check(
        &["onboard", "--step", "bots", "--headless"],
        "run this in your Ikarus checkout",
    );

    // Notes that came with a download are not the notes of this session.
    let folder = t.root.join("download");
    put(folder.join("download-NOTES.md"), "foreign text");
    let hook = || {
        let out = Command::new(t.home.join(".claude/notes-after-compaction.sh"))
            .current_dir(&folder)
            .env("GIT_CEILING_DIRECTORIES", &t.root)
            .env_remove("CLAUDE_PROJECT_DIR")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(!hook().contains("foreign text"));
    put(folder.join(".slopmeister-config/state.json"), "{}");
    assert!(hook().contains("foreign text"));
}

#[test]
fn install_mixed_plots_outside_checkout() {
    let t = Setup::new();
    let paths = Paths::new(&t.home).unwrap();
    let overlay = t.home.join(".config/slop/overlay");
    let manifest = overlay.join("bots.toml");
    bot_overlay(&t.home, &manifest);
    mode(&overlay, 0o700);
    let source = text(&manifest)
        .replace("[\"slopmeister\"]", "[\"local\", \"slopmeister\"]")
        .replace("[\"sample\"]", "[\"board\"]")
        .replace("job.md", "plots/home/orca/bots/lead.md");
    put(&manifest, &source);
    put(overlay.join("plots/local/plot.toml"), "[plot]\n");
    put(overlay.join("plots/local/plot.md"), "Local plot");
    put(
        overlay.join("plots/home/claude/notes-after-compaction.sh"),
        "Private hook",
    );
    let bot = t.home.join(".orca/bots/Example");
    put(
        bot.join("bot.json"),
        r#"{"id":"sample","name":"Example","agent":"codex","skillProjects":[]}"#,
    );

    assert!(t.ok(&["install", "--diff"]).contains("Example/SOUL.md"));
    assert!(!bot.join("SOUL.md").exists());
    assert!(!paths.state().join("install.json").exists());
    let dist = fs::read_dir(paths.data().join("dist"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_dir())
        .unwrap();
    assert!(dist.join(".digest").is_file());
    for plot in ["local", "slopmeister"] {
        assert!(dist.join("plots").join(plot).join("plot.toml").is_file());
    }
    put(t.cwd.join("dist/codex/AGENTS.md"), "Unrelated project");
    t.ok(&["install"]);
    assert_eq!(text(t.home.join(".codex/AGENTS.md")), "Private Codex");
    assert_eq!(
        text(bot.join("SOUL.md")),
        text(dist.join("orca/bots/Example/SOUL.md"))
    );
    assert_eq!(
        fs::read_link(bot.join("skills/board")).unwrap(),
        dist.join("claude/skills/board")
    );
    assert_eq!(
        text(t.home.join(".claude/notes-after-compaction.sh")),
        "Private hook"
    );
    {
        let hook = "bot-housekeeping-hook.sh";
        assert_eq!(
            text(t.home.join(".claude").join(hook)),
            text(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../assets/home/claude")
                    .join(hook)
            )
        );
    }
    assert_eq!(t.ok(&["install", "--diff"]).trim(), "no changes");
    t.ok(&["install", "drift"]);
    assert!(t.ok(&["doctor"]).contains("bots: ok"));

    let saved = snapshot(&bot.join(".slop"));
    put(
        bot.join("bot.json"),
        r#"{"id":"sample","name":"Example","agent":"claude","model":"new","skillProjects":[],"updatedAt":1}"#,
    );
    assert_eq!(t.ok(&["install", "--diff"]).trim(), "no changes");
    t.ok(&["install"]);
    t.ok(&["install", "drift"]);
    assert!(t.ok(&["doctor"]).contains("bots: ok"));
    assert_eq!(snapshot(&bot.join(".slop")), saved);
    put(
        t.home.join(".config/slop/config.toml"),
        "[features]\nonepassword=true\n",
    );
    let probe = || {
        let mut cmd = t.cmd(&t.slop);
        cmd.current_dir(&bot)
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .args(["op", "run", "--", "/usr/bin/true"]);
        cmd
    };
    t.run(probe(), "", "");
    put(&manifest, format!("{source}\n# roster edited\n"));
    t.run(probe(), "", "ikarus install --diff");
    let profile = ".orca/bots/Example/.slop/bot.json";
    assert!(
        t.ok(&["install", "--diff", profile])
            .contains("modified manifest")
    );
    t.run(probe(), "", "ikarus install --diff");
    t.ok(&["install", profile]);
    t.run(probe(), "", "");

    let original = text(t.home.join(profile));
    let active = Digest::of(&t.slop).unwrap();
    let other = slop_core::api::hex::sha256("other");
    for (link, hash) in [("current", active.as_str()), ("previous", &other)] {
        let release = Path::new("releases").join(hash);
        let bin = paths.data().join(&release).join("slop");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        if link == "current" {
            write_program(&bin, fs::read(&t.slop).unwrap(), 0o755);
        } else {
            put(&bin, "other");
        }
        mode(&bin, 0o755);
        symlink(release, paths.data().join(link)).unwrap();
    }
    let report = t.ok(&["update", "--rollback"]);
    assert!(
        report.contains("restored previous release")
            && report.contains(".orca/bots/Example")
            && report.contains("slop install -- .orca/bots/Example/skills"),
        "{report}"
    );
    assert_eq!(
        text(t.home.join(profile)),
        original.replace(active.as_str(), &other)
    );
    t.run(probe(), "", "unverified");
    assert_eq!(t.ok(&["update", "--rollback"]).trim(), restored(&t));
    assert_eq!(text(t.home.join(profile)), original);
    t.run(probe(), "", "");

    put(&manifest, source.replace("slopmeister", "missing"));
    t.check(&["install", "--diff"], "unknown planet");
    let report = t.ok(&["doctor"]);
    assert!(report.contains("home-install: problem") && report.contains("bots: unknown"));
}

#[test]
fn refresh_committed_overlay_and_restore() {
    let t = Setup::new();
    let config = t.home.join(".config/slop");
    let overlay = config.join("overlay");
    let source = config.join("overlay.source");
    let repo = t.cwd.join("private repo");
    let job = repo.join("slop/job.md");
    bot_overlay(&t.home, &overlay.join("bots.toml"));
    // A umask of 002 would leave the folder open to the group, which the program refuses.
    mode(&config, 0o700);
    put(
        overlay.join("skills/sample/SKILL.md"),
        "---\nname: sample\ndescription: sample\n---\nPrivate",
    );
    fs::create_dir(&repo).unwrap();
    fs::rename(&overlay, repo.join("slop")).unwrap();
    let git = |args: &[&str]| {
        let mut cmd = vec!["-C", repo.to_str().unwrap()];
        cmd.extend(args);
        t.git(&cmd)
    };
    git(&["init"]);
    let commit = || {
        git(&["add", "slop"]);
        git(&["commit", "-m", "Update job"]);
        git(&["rev-parse", "HEAD"])
    };
    let first = commit();
    let refresh = |revision: &str, error: &str| {
        t.check(
            &[
                "render",
                "--overlay",
                repo.to_str().unwrap(),
                "--revision",
                revision,
            ],
            error,
        )
    };
    refresh("HEAD", "full commit");
    t.check(&["render", "--rollback", "--check"], "choose");
    put(&job, "Changed job");
    let second = commit();
    put(&job, "Uncommitted");
    refresh(&first, "");
    let prior = snapshot(&overlay);
    assert_eq!(text(overlay.join("job.md")), "Private job");
    assert_eq!(text(&source).trim(), first);
    refresh(&second, "");
    refresh(&second, "");
    assert_eq!(text(overlay.join("job.md")), "Changed job");
    assert_eq!(text(&source).trim(), second);
    assert!(!t.cwd.join("dist").exists());
    let bot = t.home.join(".orca/bots/Example");
    put(
        bot.join("bot.json"),
        r#"{"name":"Example","id":"123","agent":"claude"}"#,
    );
    t.ok(&["install"]);
    assert_eq!(text(bot.join("SOUL.md")), "Changed job\nShared");
    let rollback = ["render", "--rollback"];
    let pointer: (String, [String; 2]) =
        serde_json::from_str(&text(config.join("overlay.previous"))).unwrap();
    let backup = config.join(pointer.0).join("overlay/job.md");
    put(&backup, "Edited");
    t.check(&rollback, "changed");
    put(&backup, "Private job");
    put(overlay.join("job.md"), "Local");
    t.check(&rollback, "changed");
    assert_eq!(text(overlay.join("job.md")), "Local");
    put(overlay.join("job.md"), "Changed job");
    put(&job, "");
    refresh(&commit(), "invalid overlay");
    symlink("job.md", repo.join("slop/link")).unwrap();
    refresh(&commit(), "unsafe overlay");
    assert_eq!(text(&source).trim(), second);
    t.ok(&rollback);
    assert_eq!(snapshot(&overlay), prior);
    assert_eq!(text(&source).trim(), first);
    t.ok(&["install"]);
    assert_eq!(text(bot.join("SOUL.md")), "Private job\nShared");
    fs::rename(&overlay, t.root.join("linked")).unwrap();
    symlink(t.root.join("linked"), &overlay).unwrap();
    refresh(&second, "linked overlay");
    t.check(&rollback, "linked overlay");
}

#[test]
fn update_refreshes_bot_skills_and_preserves_local_files() {
    let mut t = Setup::new();
    let paths = Paths::new(&t.home).unwrap();
    let overlay = t.home.join(".config/slop/overlay");
    let manifest = overlay.join("bots.toml");
    put(t.home.join(".config/slop/host"), "sample");
    let source = r#"version = 1
global = "rules.md"
shared = "common.md"
[[bots]]
name = "Example"
host = "sample"
role = "plot"
plots = ["slopmeister"]
skills = ["board"]
tool = "codex"
model = "default"
job = "job.md"
[[bots]]
name = "Second"
host = "sample"
role = "manager"
plots = []
skills = ["board"]
tool = "codex"
model = "default"
job = "job.md"
[[bots]]
name = "Third"
host = "sample"
role = "manager"
plots = []
skills = ["bloom"]
tool = "codex"
model = "default"
job = "job.md"
"#;
    put(&manifest, source);
    put(overlay.join("rules.md"), "Private {{TOOL}}");
    put(overlay.join("common.md"), "Shared");
    put(overlay.join("job.md"), "Private job");
    mode(&overlay, 0o700);

    // Stage an older release checkout so bot skill links start on outdated content.
    let old_stage = t.root.join("old-stage");
    fs::create_dir(&old_stage).unwrap();
    mode(&old_stage, 0o700);
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    copy(assets.join("plots"), old_stage.join("plots"));
    copy(assets.join("home"), old_stage.join("plots/home"));
    fs::create_dir(old_stage.join("src")).unwrap();
    copy(assets.join("skills"), old_stage.join("src/skills"));
    put(
        old_stage.join("dist/claude/skills/board/SKILL.md"),
        "OLD RELEASE BOARD SKILL",
    );
    put(
        old_stage.join("dist/claude/skills/bloom/SKILL.md"),
        "OLD RELEASE BLOOM SKILL",
    );
    put(old_stage.join("dist/claude/CLAUDE.md"), "Old global");

    let example = t.home.join(".orca/bots/Example");
    let second = t.home.join(".orca/bots/Second");
    put(
        example.join("bot.json"),
        r#"{"id":"ex-1","name":"Example","skillProjects":[]}"#,
    );
    put(
        second.join("bot.json"),
        r#"{"id":"ex-2","name":"Second","skillProjects":[]}"#,
    );
    put(example.join("NOTES.md"), "private bot notes");
    put(example.join("memory/daily.md"), "private bot memory");
    put(example.join("skills/own-skill/SKILL.md"), "bot own skill");
    let custom_target = t.home.join("custom-skill");
    put(custom_target.join("SKILL.md"), "custom linked skill");
    symlink(&custom_target, example.join("skills/custom-link")).unwrap();

    t.cwd = old_stage.clone();
    t.ok(&["install"]);
    assert_eq!(
        text(example.join("skills/board/SKILL.md")),
        "OLD RELEASE BOARD SKILL"
    );
    assert_eq!(
        text(second.join("skills/board/SKILL.md")),
        "OLD RELEASE BOARD SKILL"
    );
    t.cwd = t.home.clone();

    let new_digest = Digest::of(&t.slop).unwrap();
    let old_digest = slop_core::api::hex::sha256("old-release");
    let new_rel = Path::new("releases").join(new_digest.as_str());
    let old_rel = Path::new("releases").join(&old_digest);
    let new_bin = paths.data().join(&new_rel).join("slop");
    let old_bin = paths.data().join(&old_rel).join("slop");
    fs::create_dir_all(new_bin.parent().unwrap()).unwrap();
    write_program(&new_bin, fs::read(&t.slop).unwrap(), 0o755);
    put(&old_bin, "old-release");
    mode(&old_bin, 0o755);
    symlink(&old_rel, paths.data().join("current")).unwrap();
    symlink(&new_rel, paths.data().join("previous")).unwrap();

    // Update from old release to the real binary refreshes delivered skills and keeps local files.
    let report = t.ok(&["update", "--rollback"]);
    assert_eq!(report.trim(), restored(&t));
    let expected_board = text(assets.join("skills/board/SKILL.md"));
    for bot in [&example, &second] {
        let link = fs::read_link(bot.join("skills/board")).unwrap();
        assert!(
            link.starts_with(paths.data().join("dist")),
            "expected release dist target, got {link:?}"
        );
        assert_eq!(text(bot.join("skills/board/SKILL.md")), expected_board);
        let profile: serde_json::Value =
            serde_json::from_str(&text(bot.join(".slop/bot.json"))).unwrap();
        assert_eq!(profile["release"], new_digest.as_str());
    }
    assert_eq!(text(example.join("NOTES.md")), "private bot notes");
    assert_eq!(text(example.join("memory/daily.md")), "private bot memory");
    assert_eq!(
        text(example.join("skills/own-skill/SKILL.md")),
        "bot own skill"
    );
    assert_eq!(
        fs::read_link(example.join("skills/custom-link")).unwrap(),
        custom_target
    );

    // An unreviewed bots.toml edit changing skills must not be applied by ikarus update.
    let profile_before = text(example.join(".slop/bot.json"));
    put(
        &manifest,
        source.replace(r#"skills = ["board"]"#, r#"skills = ["board", "bloom"]"#),
    );
    fs::remove_file(paths.data().join("current")).unwrap();
    fs::remove_file(paths.data().join("previous")).unwrap();
    symlink(&old_rel, paths.data().join("current")).unwrap();
    symlink(&new_rel, paths.data().join("previous")).unwrap();
    let skipped = t.ok(&["update", "--rollback"]);
    assert!(
        skipped.contains("restored previous release")
            && skipped.contains(".orca/bots/Example")
            && skipped.contains("roster changed")
            && skipped.contains("ikarus install --diff"),
        "{skipped}"
    );
    assert!(!example.join("skills/bloom").exists() && !example.join("skills/hologram").exists());
    assert_eq!(text(example.join(".slop/bot.json")), profile_before);

    // Partial failure & identity change: renaming Second's bot.json to another roster entry
    // must be skipped (not given Third's bloom skill) while healthy Example refreshes cleanly.
    put(&manifest, source);
    t.cwd = old_stage.clone();
    t.ok(&["install"]);
    t.cwd = t.home.clone();
    assert_eq!(
        text(example.join("skills/board/SKILL.md")),
        "OLD RELEASE BOARD SKILL"
    );
    put(
        second.join("bot.json"),
        r#"{"id":"ex-2","name":"Third","skillProjects":[]}"#,
    );
    fs::remove_file(paths.data().join("current")).unwrap();
    fs::remove_file(paths.data().join("previous")).unwrap();
    symlink(&old_rel, paths.data().join("current")).unwrap();
    symlink(&new_rel, paths.data().join("previous")).unwrap();
    let partial = t.ok(&["update", "--rollback"]);
    assert!(
        partial.contains("restored previous release")
            && partial.contains(".orca/bots/Second")
            && partial.contains("ikarus install --diff")
            && !partial.contains(".orca/bots/Example"),
        "{partial}"
    );
    assert_eq!(text(example.join("skills/board/SKILL.md")), expected_board);
    assert_eq!(
        text(second.join("skills/board/SKILL.md")),
        "OLD RELEASE BOARD SKILL"
    );
    assert!(!second.join("skills/bloom").exists() && !second.join("skills/hologram").exists());

    // Removing bots.toml must not expand a manifest-installed bot's skill set.
    fs::remove_file(&manifest).unwrap();
    fs::remove_file(paths.data().join("current")).unwrap();
    fs::remove_file(paths.data().join("previous")).unwrap();
    symlink(&old_rel, paths.data().join("current")).unwrap();
    symlink(&new_rel, paths.data().join("previous")).unwrap();
    let removed = t.ok(&["update", "--rollback"]);
    assert!(
        removed.contains("restored previous release")
            && removed.contains(".orca/bots/Example")
            && removed.contains("roster changed")
            && removed.contains("ikarus install --diff"),
        "{removed}"
    );
    assert!(!example.join("skills/bloom").exists() && !example.join("skills/hologram").exists());
}

#[test]
fn update_refreshes_manifestless_bot_skills_and_preserves_own_files() {
    let mut t = Setup::new();
    let paths = Paths::new(&t.home).unwrap();
    let old_stage = t.root.join("old-stage");
    put(
        old_stage.join("dist/claude/skills/board/SKILL.md"),
        "OLD MANIFESTLESS BOARD",
    );
    put(old_stage.join("dist/claude/CLAUDE.md"), "Old global");
    let bot = t.home.join(".orca/bots/Solo");
    put(bot.join("bot.json"), "{}");
    put(bot.join("NOTES.md"), "solo notes");
    put(bot.join("skills/own/SKILL.md"), "solo own skill");

    t.cwd = old_stage;
    t.ok(&["install"]);
    t.cwd = t.home.clone();
    assert_eq!(
        text(bot.join("skills/board/SKILL.md")),
        "OLD MANIFESTLESS BOARD"
    );

    let new_digest = Digest::of(&t.slop).unwrap();
    let old_digest = slop_core::api::hex::sha256("old-manifestless");
    let new_rel = Path::new("releases").join(new_digest.as_str());
    let old_rel = Path::new("releases").join(&old_digest);
    let new_bin = paths.data().join(&new_rel).join("slop");
    let old_bin = paths.data().join(&old_rel).join("slop");
    fs::create_dir_all(new_bin.parent().unwrap()).unwrap();
    write_program(&new_bin, fs::read(&t.slop).unwrap(), 0o755);
    put(&old_bin, "old-manifestless");
    mode(&old_bin, 0o755);
    symlink(&old_rel, paths.data().join("current")).unwrap();
    symlink(&new_rel, paths.data().join("previous")).unwrap();

    assert_eq!(t.ok(&["update", "--rollback"]).trim(), restored(&t));
    let expected =
        text(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/skills/board/SKILL.md"));
    assert_eq!(text(bot.join("skills/board/SKILL.md")), expected);
    assert_eq!(text(bot.join("NOTES.md")), "solo notes");
    assert_eq!(text(bot.join("skills/own/SKILL.md")), "solo own skill");

    // One unsafe bot folder is named, the others are refreshed.
    let bad = t.home.join(".orca/bots/Bad");
    put(bad.join("bot.json"), "{}");
    put(bad.join("skills/own/SKILL.md"), "bad own skill");
    t.cwd = t.root.join("old-stage");
    t.ok(&["install"]);
    t.cwd = t.home.clone();
    let (real, moved) = (bad.join("skills"), bad.join("moved"));
    fs::rename(&real, &moved).unwrap();
    symlink(&moved, &real).unwrap();
    fs::remove_file(paths.data().join("current")).unwrap();
    fs::remove_file(paths.data().join("previous")).unwrap();
    symlink(&old_rel, paths.data().join("current")).unwrap();
    symlink(&new_rel, paths.data().join("previous")).unwrap();
    let partial = t.ok(&["update", "--rollback"]);
    assert!(
        partial.contains("restored previous release")
            && partial.contains(".orca/bots/Bad (unsafe parent directory")
            && !partial.contains(".orca/bots/Solo"),
        "{partial}"
    );
    assert_eq!(text(bot.join("skills/board/SKILL.md")), expected);
    assert_eq!(text(moved.join("board/SKILL.md")), "OLD MANIFESTLESS BOARD");

    // After the repair, the printed command works from any folder.
    fs::remove_file(&real).unwrap();
    fs::rename(&moved, &real).unwrap();
    let (_, repair) = partial.trim().split_once("run: ").unwrap();
    let mut shell = t.cmd("/bin/sh");
    shell.current_dir("/").args(["-c", repair]);
    t.run(shell, "", "");
    assert_eq!(text(real.join("board/SKILL.md")), expected);
    assert_eq!(text(real.join("own/SKILL.md")), "bad own skill");

    // Outside a checkout and without bots.toml, plain install --diff still refuses.
    let empty = Setup::new();
    empty.check(&["install", "--diff"], "no matching rendered files");
    assert!(!empty.home.join(".local/share/slop/dist").exists());
}
