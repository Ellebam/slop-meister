use serde_json::Value;
use slop_setup::render::run;
use std::fs;

#[test]
fn declared_approval_guards_reach_shared_and_named_bot_templates() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Render this fixture as a public checkout even when TMPDIR is outside one.
    fs::write(root.join("Cargo.toml"), "").unwrap();
    let bots = root.join("plots/home/orca/bots");
    fs::create_dir_all(&bots).unwrap();
    fs::write(root.join("plots/home/global.md"), "Global").unwrap();
    fs::write(bots.join("bot.md"), "Shared").unwrap();
    fs::write(bots.join("example.md"), "+++\nplots=['demo']\n+++\n\nJob").unwrap();
    let demo = root.join("plots/demo");
    fs::create_dir(&demo).unwrap();
    fs::write(demo.join("plot.md"), "Demo").unwrap();
    fs::write(
        demo.join("plot.toml"),
        "[target]\nservice_actions=['jira-read','jira-read']",
    )
    .unwrap();
    fs::create_dir_all(root.join("src/claude")).unwrap();
    fs::write(root.join("src/claude/settings.json"), "{}").unwrap();
    let source = slop_policy::rules::SOURCE;
    let policy = root.join("src/permissions.toml");
    fs::write(&policy, source).unwrap();
    run(root, false).unwrap();
    let templates = ["bot-settings.json.tmpl", "example/settings.json.tmpl"];
    let settings = |name: &str| {
        let path = root.join("dist/claude/bots").join(name);
        serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap()
    };
    let before = templates.map(settings);
    for template in &before {
        let allows = template["permissions"]["allow"].as_array().unwrap();
        for rule in [
            "Bash(slop action jira-read *)",
            "Bash(ikarus action jira-read *)",
            "Bash(slop launch *)",
            "Bash(ikarus launch *)",
        ] {
            assert_eq!(allows.iter().filter(|allow| *allow == rule).count(), 1);
        }
        assert!(!template.to_string().contains("entry.py"));
    }
    let guards = r#"
[[command]]
prefixes = ["* bot item set --ask*", "* bot item set * --ask*"]
decision = "deny"
why = "Keep approval requests on the board."
"#;
    fs::write(policy, format!("{source}{guards}")).unwrap();
    run(root, false).unwrap();
    for (name, original) in templates.into_iter().zip(before) {
        let mut actual = settings(name);
        let deny = actual["permissions"]["deny"].as_array_mut().unwrap();
        for guard in [
            "Bash(* bot item set --ask*)",
            "Bash(* bot item set * --ask*)",
        ] {
            let index = deny.iter().position(|rule| rule == guard).expect(guard);
            deny.remove(index);
        }
        assert_eq!(actual, original, "{name}");
    }
}
