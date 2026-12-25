use super::*;

#[test]
fn install_and_onboard_preserve_local_edits() {
    let t = minimal();
    t.ok(&["install", "--diff"]);
    assert_eq!(t.home.read_dir().unwrap().count(), 0);
    t.ok(&["install"]);
    assert_eq!(t.ok(&["install", "--diff"]).trim(), "no changes");
    let target = ".codex/AGENTS.md";
    let sentinel = t.home.join(target);
    fs::write(&sentinel, "local edits").unwrap();
    t.ok(&["install"]);
    assert_eq!(text(&sentinel), "local edits");
    t.ok(&["install", "--reset", target]);
    assert_eq!(text(&sentinel), text(t.cwd.join("dist/codex/AGENTS.md")));
    t.ok(&["install", "--rollback", target]);
    assert_eq!(text(sentinel), "local edits");
    let bot = t.home.join(".orca/bots/Build | Manager");
    put(bot.join("bot.json"), r#"{"skillProjects":[]}"#);
    let soul = bot.join("SOUL.md");
    put(&soul, "Describe Build | Manager here");
    let args = [
        "onboard",
        "--headless",
        "--step",
        "bots",
        "--bot",
        "Build | Manager",
        "alpha,beta",
    ];
    t.ok(&args);
    let manifest = t.home.join(".config/ikarus/overlay/bots.toml");
    let before = text(&manifest);
    assert!(before.contains("Build | Manager") && before.contains("alpha"));
    assert!(text(&soul).contains("--managed-by 'bot:Build | Manager'"));
    assert!(text(&soul).contains("Managed planets: alpha, beta"));
    assert!(bot.join("skills/prepare/SKILL.md").is_file());
    put(&soul, "private job");
    t.ok(&args);
    assert_eq!(text(soul), "private job");
    assert_eq!(text(manifest), before);
}

#[test]
fn bot_manifest_validation_and_drift() {
    let t = minimal();
    let cfg = t.home.join(".config/slop");
    let overlay = cfg.join("overlay");
    put(overlay.join("bots/shop.md"), "You run the shop.\n");
    put(overlay.join("bots/bot.md"), "Shared rules.\n");
    mode(&overlay, 0o700);
    let path = overlay.join("bots.toml");
    let source = r#"version = 1
global = "plots/home/global.md"
shared = "bots/bot.md"

[[bots]]
name = "shopbot"
host = "mac"
role = "plot"
plots = ["alpha"]
skills = ["prepare"]
tool = "agy"
model = "default"
job = "bots/shop.md"
"#;
    put(
        overlay.join("plots/template/plot.toml"),
        "[plot]\nopen-points = [\"target\"]\n",
    );
    for (old, new, error) in [
        ("alpha", "missing", "9: unknown planet"),
        ("alpha", "template", "9: template planet"),
        ("prepare", "missing", "10: unknown skill"),
        ("shop.md", "missing.md", "13: missing or unsafe job"),
        ("shop.md", "../shop.md", "13: missing or unsafe job"),
        ("shopbot", "-flag", "6: invalid bot name"),
    ] {
        put(&path, source.replace(old, new));
        t.check(&["check"], &format!("bots.toml:{error}"));
    }
    put(
        &path,
        format!(
            "{source}[[bots]]{}",
            source
                .split_once("[[bots]]")
                .unwrap()
                .1
                .replace("shopbot", "other")
        ),
    );
    t.check(&["check"], "bots.toml:18: duplicate planet owner");
    put(&path, source);
    t.lean_check();
    put(cfg.join("host"), "mac\n");
    let offer = t.ok(&["onboard", "--step", "bots", "--headless"]);
    let orca = if cfg!(target_os = "macos") {
        "orca"
    } else {
        "orca-ide"
    };
    assert!(
        offer.contains(&format!("use {orca} bot create --offer"))
            && offer.contains("Describe shopbot here")
    );
    for (tool, agent) in [("agy", "antigravity"), ("claude", "claude")] {
        let custom = source.replace("agy", tool).replace(
            "model = \"default\"",
            "model = \"other model\"\neffort = \"high\"",
        );
        put(&path, custom);
        let options = format!("--agent '{agent}' --model 'other model' --effort 'high'");
        assert!(t.ok(&["install"]).contains(&options));
        let reset = t.ok(&["onboard", "--step", "bots", "--headless"]);
        assert!(reset.contains(&format!("run {orca} bot set --bot 'shopbot' {options}")));
    }
    put(&path, source);
    assert!(!t.home.join(".orca/bots").exists());
    let bot = t.home.join(".orca/bots/shopbot-123");
    put(
        bot.join("bot.json"),
        r#"{"name":"shopbot","id":"123","skillProjects":[]}"#,
    );
    let soul = bot.join("SOUL.md");
    let starter = "Describe shopbot here";
    put(&soul, starter);
    assert!(t.ok(&["install", "--diff"]).contains("shopbot-123/SOUL.md"));
    assert_eq!(text(&soul), starter);
    t.ok(&["install"]);
    let expected = "You run the shop.\n\nShared rules.\n";
    assert_eq!(text(&soul), expected);
    assert!(!bot.join("skills/publish").exists());
    assert_eq!(t.ok(&["install"]).trim(), "no changes");
    assert_eq!(t.ok(&["install", "--diff"]).trim(), "no changes");
    let link = bot.join("skills/prepare");
    let inventory = t.cwd.join("dist/claude/skills");
    assert_eq!(link.canonicalize().unwrap(), inventory.join("prepare"));
    let doctor = |expected: &[&str]| {
        let report = t.ok(&["doctor"]);
        for value in expected {
            assert!(report.contains(value), "{value} missing: {report}");
        }
    };
    doctor(&["bots: ok"]);
    fs::remove_file(&link).unwrap();
    doctor(&["missing 1", "bots: problem"]);
    fs::create_dir(&link).unwrap();
    doctor(&["collisions 1", "bots: problem"]);
    fs::remove_dir(&link).unwrap();
    t.ok(&["install"]);
    let hidden = inventory.with_file_name("hidden");
    fs::rename(&inventory, &hidden).unwrap();
    doctor(&["skill inventory unknown", "bots: problem"]);
    fs::rename(hidden, inventory).unwrap();
    doctor(&["bots: ok"]);
    put(cfg.join("host"), "other\n");
    put(&soul, starter);
    t.ok(&["install"]);
    assert_eq!(text(&soul), starter);
    doctor(&[
        "wrong host, assigned to mac",
        "check the local alias",
        "placeholder job for shopbot",
        "bots: problem",
    ]);
    put(cfg.join("host"), "mac\n");
    let custom = format!("{starter}\nCustom job");
    put(&soul, &custom);
    t.ok(&["install"]);
    assert_eq!(text(&soul), custom);
    let target = ".orca/bots/shopbot-123/SOUL.md";
    for answer in ["no\n", "yes\n"] {
        let mut cmd = t.cmd(&t.slop);
        cmd.args(["install", "--reset", target]);
        t.run(cmd, answer, "");
        assert_eq!(
            text(&soul),
            if answer == "yes\n" { expected } else { &custom }
        );
    }
    t.ok(&["install", "--rollback", target]);
    t.ok(&["install"]);
    assert_eq!(text(&soul), custom);
    put(
        &soul,
        "# shopbot\n\nDescribe shopbot here: what it is for, how it talks, and what it must never do.\n",
    );
    doctor(&["linked 1, missing 0", "missing or placeholder job"]);
    t.ok(&["install"]);
    assert_eq!(text(&soul), expected);
    assert!(!t.ok(&["doctor"]).contains("missing or placeholder job"));
    let other = t.home.join(".orca/bots/chief");
    put(other.join("bot.json"), r#"{"name":"chief"}"#);
    put(other.join("SOUL.md"), "Personal job");
    t.ok(&["install"]);
    doctor(&[
        "bot chief: undeclared, run ikarus onboard --step bots",
        "bots: problem",
    ]);
    assert!(!other.join("skills").exists());
    assert_eq!(text(other.join("SOUL.md")), "Personal job");
    put(other.join("SOUL.md"), "Describe chief here");
    doctor(&["placeholder job for chief, run ikarus onboard --step bots"]);
}
