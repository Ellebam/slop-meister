use super::*;

#[test]
fn render_and_check_detect_single_faults() {
    let t = minimal();
    let root = &t.cwd;
    let dist = root.join("dist");
    let before = snapshot(&dist);
    t.ok(&["render"]);
    assert_eq!(snapshot(&dist), before);
    let agent = dist.join("codex/AGENTS.md");
    let saved = agent.metadata().unwrap().permissions().mode();
    mode(&agent, 0o600);
    t.ok(&["render", "--check"]);
    mode(&agent, 0o700);
    t.check(&["render", "--check"], "dist/codex/AGENTS.md is stale");
    mode(&agent, saved);
    t.lean_check();
    for (name, old, new, error) in [
        (
            "plots/beta/plot.md",
            "Work on beta",
            "Work on alpha",
            "duplicate rule body",
        ),
        (
            "src/skills/prepare/SKILL.md",
            "preparation",
            "publication",
            "duplicate owner",
        ),
        (
            "src/skills/prepare/SKILL.md",
            "## Plan",
            "## List",
            "missing ## Plan",
        ),
        (
            "src/skills/prepare/SKILL.md",
            "render --check",
            "render --bad",
            "unknown flag",
        ),
        (
            "src/skills/prepare/SKILL.md",
            "render --check",
            "typo --check",
            "unknown command",
        ),
        (
            "src/skills/prepare/SKILL.md",
            "slop render --check",
            "ikarus typo --check",
            "unknown command",
        ),
        (
            "src/skills/prepare/SKILL.md",
            "slop render --check",
            "ikarus render --bad",
            "unknown flag",
        ),
        (
            "src/skills/prepare/SKILL.md",
            "#publish",
            "#wrong",
            "missing anchor",
        ),
        (
            "src/skills/prepare/SKILL.md",
            "../publish/SKILL.md#publish",
            "../../../models.toml",
            "link outside",
        ),
        (
            "src/skills/publish/SKILL.md",
            "Run ",
            "[Loop](../prepare/SKILL.md)\nRun ",
            "delegation cycle",
        ),
        (
            "src/skills/publish/SKILL.md",
            "sh reviewed",
            "sh reviewed\nexit 0",
            "digest mismatch",
        ),
        (
            "src/skills/publish/SKILL.md",
            " intact\n```",
            " intact",
            "unclosed fence",
        ),
        ("cellar/CUSTOMER.md", "#rule", "#renamed", "missing anchor"),
        (
            "permissions.toml",
            "\"root\", ",
            "",
            "command or flag mismatch",
        ),
        ("models.toml", "skill = 1600", "skill = 1", "token budget"),
        (
            "plots/home/global.md",
            "#",
            &format!("#{}", "x".repeat(6300)),
            "byte budget",
        ),
        (
            "plots/alpha/plot.md",
            "alpha",
            "SYNTHETIC_99",
            "private identifier",
        ),
        (
            "dist/agy/AGENTS.md",
            "#",
            "# SYNTHETIC_99",
            "private identifier",
        ),
        ("dist/opencode/AGENTS.md", "#", "# drift", "is stale"),
    ] {
        let file = root.join(name);
        let original = text(&file);
        assert!(original.contains(old));
        fs::write(&file, original.replacen(old, new, 1)).unwrap();
        if error == "digest mismatch" {
            t.ok(&["render"]);
        }
        t.check(&["check"], error);
        fs::write(&file, original).unwrap();
        if error == "digest mismatch" {
            t.ok(&["render"]);
        }
    }
    t.lean_check();
}

#[test]
fn notes_examples_accept_either_spelling_but_only_declared_commands() {
    let t = minimal();
    let rules = t.cwd.join("permissions.toml");
    let skill = t.cwd.join("src/skills/prepare/SKILL.md");
    let declarations = text(&rules) + "\"mainframe commit\" = []\ndoctor = [\"cellar\"]\n";
    let example =
        text(&skill) + "Use `ikarus doctor --mainframe notes` and `ikarus cellar commit`.\n";
    put(&rules, &declarations);
    put(&skill, &example);
    t.ok(&["render"]);
    t.lean_check();
    put(&rules, declarations.replace("mainframe", "cellar"));
    put(&skill, example.replace("cellar commit", "mainframe sweep"));
    t.ok(&["render"]);
    t.check(&["check"], "unknown command");
}

#[test]
fn delivered_links_stay_inside_the_workspace() {
    let t = minimal();
    let root = &t.cwd;
    put(root.join("target-repo/README.md"), "# Build\n");
    let rules = root.join("permissions.toml");
    fs::write(&rules, text(&rules) + "\"cellar commit\" = []\n").unwrap();
    let skill = root.join("src/skills/prepare/SKILL.md");
    let original = text(&skill)
        + r#"[Context](../../../cellar/CONTEXT.md#context) and [Build](../../../target-repo/README.md#build).
```md
[Example](../../../cellar/literal.md)
```
See `slop help` and `slop check --help`.
Use `slop check --root=. --json` before `slop cellar commit`.
"#;
    fs::write(&skill, &original).unwrap();
    let notes = root.join("plots/alpha/skills/prepare/notes.md");
    put(&notes, "# Extra\n");
    t.ok(&["render"]);
    t.lean_check();
    for client in ["claude", "codex", "agy", "opencode"] {
        let dist = root.join("dist").join(client);
        let main = text(dist.join("skills/prepare/SKILL.md"));
        for expected in [
            "(../../../../cellar/CONTEXT.md#context)",
            "(../../../../target-repo/README.md#build)",
            "(../../../cellar/literal.md)",
            "(../publish/SKILL.md#publish)",
        ] {
            assert!(main.contains(expected));
        }
        let delivered = dist.join("targets/alpha/skills/prepare");
        assert!(
            text(delivered.join("SKILL.md"))
                .contains("(../../../../skills/publish/SKILL.md#publish)")
        );
        assert_eq!(
            delivered
                .join("../../../../skills/publish/SKILL.md")
                .canonicalize()
                .unwrap(),
            dist.join("skills/publish/SKILL.md")
        );
        assert!(delivered.join("notes.md").is_file());
    }
    fs::write(&skill, original.replacen("#publish", "#wrong", 1)).unwrap();
    t.ok(&["render"]);
    t.check(&["check"], "missing anchor");
    fs::write(&skill, original).unwrap();
    for bad in [
        "../../../../../../../patterns",
        "../../../../../../models.toml",
    ] {
        put(&notes, format!("# Extra\n\nRead [Outside]({bad}).\n"));
        t.ok(&["render"]);
        t.check(&["check"], "link outside");
    }
}

#[test]
fn check_names_dead_links_in_the_public_docs() {
    let mut t = Setup::new();
    t.cwd = t.root.join("work");
    put(t.root.join("patterns"), "SYNTHETIC_99\n");
    fs::create_dir(&t.cwd).unwrap();
    copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets"), &t.cwd);
    put(t.cwd.join("README.md"), "[Guide](docs/guide.md#begin)\n");
    put(t.cwd.join("docs/guide.md"), "# Guide\n\n## Begin\n");
    t.ok(&["check", "--kind", "quality"]);
    put(t.cwd.join("docs/guide.md"), "# Guide\n\n## Start\n");
    t.check(
        &["check", "--kind", "quality"],
        "README.md:1: missing heading: docs/guide.md#begin",
    );
    // Another workspace keeps its own rules, which know no picture in an HTML tag.
    let t = minimal();
    put(t.cwd.join("docs/guide.md"), "<img src=\"gone.png\">\n");
    t.ok(&["check", "--kind", "quality"]);
}
