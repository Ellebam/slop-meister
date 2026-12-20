#[path = "install/binary.rs"]
mod binary;

use slop_testkit::api::Sandbox;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

fn put(home: &Path, name: &str, data: &[u8]) {
    let path = home.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn install(sandbox: &Sandbox, args: &[&str]) -> String {
    run_install(sandbox.command(env!("CARGO_BIN_EXE_slop")), args)
}

fn run_install(mut command: std::process::Command, args: &[&str]) -> String {
    let output = command.arg("install").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn restore_hook() {
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home();
    let hook = ".codex/hooks.json";
    let original = b"{ \"hooks\": {} }\n";
    put(
        home,
        "dist/codex/config.toml",
        b"[features]\nmemories=false",
    );
    put(home, hook, original);
    install(&sandbox, &[]);
    let changed = fs::read(home.join(hook)).unwrap();
    assert_ne!(changed, original);
    assert!(install(&sandbox, &["--diff", "--rollback", hook]).contains(hook));
    assert_eq!(fs::read(home.join(hook)).unwrap(), changed);
    install(&sandbox, &["--rollback", hook]);
    assert_eq!(fs::read(home.join(hook)).unwrap(), original);
}

#[test]
fn undo_creations_moves_and_retirements_without_the_render() {
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home();
    let link = ".orca/bots/demo/skills/run";
    put(home, ".orca/bots/demo/bot.json", b"{}");
    put(home, "dist/claude/skills/run/SKILL.md", b"job");
    put(home, "dist/claude/CLAUDE.md", b"global");
    install(&sandbox, &[]);
    let target = fs::read_link(home.join(link)).unwrap();
    install(&sandbox, &["--rollback", link]);
    assert!(!home.join(link).is_symlink());
    install(&sandbox, &[]);
    fs::rename(home.join("dist/claude/skills"), home.join("moved")).unwrap();
    put(
        home,
        ".config/slop/config.toml",
        b"[paths]\nskills='~/moved'\n",
    );
    install(&sandbox, &[]);
    assert_eq!(
        fs::read_link(home.join(link)).unwrap(),
        home.join("moved/run")
    );
    install(&sandbox, &["--rollback", link]);
    assert_eq!(fs::read_link(home.join(link)).unwrap(), target);
    fs::rename(home.join("moved/run"), home.join("gone")).unwrap();
    install(&sandbox, &[]);
    assert!(!home.join(link).is_symlink());
    fs::rename(home.join("dist"), home.join("old")).unwrap();
    install(&sandbox, &["--rollback", link]);
    assert_eq!(fs::read_link(home.join(link)).unwrap(), target);
    install(&sandbox, &["--rollback", ".claude/CLAUDE.md"]);
    assert!(!home.join(".claude/CLAUDE.md").exists());
}

fn refuse(sandbox: &Sandbox, args: &[&str], reason: &str) {
    let output = sandbox
        .command(env!("CARGO_BIN_EXE_slop"))
        .arg("install")
        .args(args)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains(reason) && !error.contains("SENTINEL"),
        "{error}"
    );
}

#[test]
fn rollback_preserves_changed_files_and_foreign_links() {
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home();
    let link = ".orca/bots/demo/skills/run";
    let name = ".claude/CLAUDE.md";
    put(home, ".orca/bots/demo/bot.json", b"{}");
    put(home, "dist/claude/skills/run/SKILL.md", b"job");
    put(home, "dist/claude/CLAUDE.md", b"global");
    install(&sandbox, &[]);
    put(home, name, b"edited");
    refuse(&sandbox, &["--rollback", name], "changed");
    assert_eq!(fs::read(home.join(name)).unwrap(), b"edited");
    let target = fs::read_link(home.join(link)).unwrap();
    fs::rename(home.join(link), home.join("old")).unwrap();
    std::os::unix::fs::symlink(target, home.join(link)).unwrap();
    refuse(&sandbox, &["--rollback", link], "changed");
    assert!(home.join(link).is_symlink());
}

const SOUL: &str = ".orca/bots/demo/SOUL.md";
const BOT: &str = ".orca/bots/demo/.claude/settings.json";
const CLAUDE: &str = ".claude/settings.json";
const AGY: &str = ".gemini/antigravity-cli/settings.json";
const RULES: &str = ".codex/rules/permissions.rules";
const LEDGER: &str = ".local/state/slop/install.json";
const CREATED: [&str; 3] = [
    ".codex/config.toml",
    ".claude/CLAUDE.md",
    ".orca/bots/demo/skills/run",
];
const ORIGINALS: &[(&str, &[u8])] = &[
    (SOUL, b"my SENTINEL job"),
    (BOT, br#"{"old":"SENTINEL"}"#),
    (CLAUDE, br#"{"env":{"custom":"SENTINEL"},"permissions":{"deny":["personal"],"allow":["local"]},"hooks":{"Stop":[{"hooks":[{"command":"custom"}]}]}}"#),
    (AGY, br#"{"theme":"SENTINEL","permissions":{"deny":["mine"]}}"#),
    (RULES, b"# SENTINEL\nprefix_rule(pattern=[\"custom\"], decision=\"prompt\")"),
    (".codex/hooks.json", b"{ \"hooks\": {} }\n"),
    (".gemini/config/hooks.json", b"{\"other\":{\"note\":\"SENTINEL\"}}"),
];

fn stage_settings(home: &Path, files: &[&str]) {
    use slop_core::api::{paths::Paths, release::Digest};
    let isolated = home.join("public");
    fs::create_dir(&isolated).unwrap();
    let paths = Paths::new(&isolated).unwrap();
    let tree = slop_setup::api::workspace_tree(&paths, &Digest::try_from("0".repeat(64)).unwrap())
        .unwrap();
    for file in files {
        put(
            home,
            &format!("dist/{file}"),
            &fs::read(tree.join(file)).unwrap(),
        );
    }
}

fn workstation() -> Sandbox {
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home();
    for (name, data) in ORIGINALS {
        put(home, name, data);
    }
    put(home, ".orca/bots/demo/bot.json", b"{}");
    put(home, "dist/claude/skills/run/SKILL.md", b"job");
    put(home, "dist/orca/bots/demo/SOUL.md", b"reviewed");
    put(
        home,
        "dist/claude/bots/bot-settings.json.tmpl",
        br#"{"job":"ready"}"#,
    );
    put(
        home,
        "dist/codex/config.toml",
        b"[features]\nmemories=false",
    );
    put(home, "dist/claude/CLAUDE.md", b"new file");
    stage_settings(
        home,
        &[
            "claude/settings.json",
            "codex/rules/permissions.rules",
            "agy/settings.json",
        ],
    );
    sandbox
}

fn code(preview: &str) -> &str {
    preview
        .split_once("--adopt ")
        .expect("missing adoption option")
        .1
        .split_whitespace()
        .next()
        .unwrap()
}

#[test]
fn migrate_and_restore() {
    let sandbox = workstation();
    let home = sandbox.home();
    let hooks = home.join(".codex/hooks.json");
    fs::set_permissions(&hooks, fs::Permissions::from_mode(0o640)).unwrap();
    let preview = install(&sandbox, &["--diff"]);
    assert!(!preview.contains("SENTINEL"));
    assert!(!home.join(LEDGER).exists());
    for (path, _) in ORIGINALS {
        assert!(preview.contains(path));
    }
    for path in CREATED {
        assert!(preview.contains(path));
    }
    let report = install(&sandbox, &["--adopt", code(&preview)]);
    assert!(!report.contains("SENTINEL"));
    let json = |p: &str| {
        serde_json::from_slice::<serde_json::Value>(&fs::read(home.join(p)).unwrap()).unwrap()
    };
    assert_eq!(json(BOT)["job"], "ready");
    assert_eq!(fs::read(home.join(SOUL)).unwrap(), b"reviewed");
    let claude = json(CLAUDE);
    assert_eq!(claude["env"]["custom"], "SENTINEL");
    assert_eq!(claude["permissions"]["allow"], serde_json::json!(["local"]));
    assert_eq!(claude["permissions"]["deny"][0], "personal");
    assert!(claude["permissions"]["deny"].to_string().contains("Bash("));
    assert_eq!(claude["hooks"]["Stop"][0]["hooks"][0]["command"], "custom");
    assert_eq!(claude["autoMemoryEnabled"], false);
    let agy = json(AGY);
    assert_eq!(agy["theme"], "SENTINEL");
    assert_eq!(agy["permissions"]["deny"][0], "mine");
    assert!(
        agy["permissions"]["deny"]
            .to_string()
            .contains("write_file(")
    );
    let rules = fs::read_to_string(home.join(RULES)).unwrap();
    assert!(rules.as_bytes().starts_with(ORIGINALS[4].1));
    assert!(rules.contains("decision=\"forbidden\""));
    assert!(rules.contains(r#"pattern=["op", "run"], decision="allow""#));
    assert!(!rules.contains(r#"pattern=["gh", "pr", "view"]"#));
    assert_eq!(install(&sandbox, &["--diff"]).trim(), "no changes");
    assert_eq!(install(&sandbox, &[]).trim(), "no changes");
    for (path, data) in ORIGINALS {
        install(&sandbox, &["--rollback", path]);
        assert_eq!(fs::read(home.join(path)).unwrap(), *data);
    }
    assert_eq!(
        fs::metadata(hooks).unwrap().permissions().mode() & 0o777,
        0o640
    );
    for path in CREATED {
        install(&sandbox, &["--rollback", path]);
        assert!(home.join(path).symlink_metadata().is_err());
    }
}

#[test]
fn stale_or_ambiguous_adoption_writes_nothing() {
    let sandbox = workstation();
    let home = sandbox.home();
    let preview = install(&sandbox, &["--diff"]);
    let digest = code(&preview);
    refuse(
        &sandbox,
        &["--adopt", digest, "--adopt", digest],
        "repeated",
    );
    refuse(&sandbox, &["--adopt", digest, SOUL], "review");
    put(home, "dist/claude/CLAUDE.md", b"different");
    refuse(&sandbox, &["--adopt", digest], "review");
    put(home, "dist/claude/CLAUDE.md", b"new file");
    put(home, SOUL, b"later edit");
    refuse(&sandbox, &["--adopt", digest], "review");
    for name in [SOUL, BOT, CLAUDE, AGY, RULES] {
        let path = home.join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o660)).unwrap();
        refuse(&sandbox, &["--adopt", digest], "unsafe");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(fs::read(home.join(SOUL)).unwrap(), b"later edit");
    assert!(!home.join(".codex/config.toml").exists());
    assert!(!home.join(LEDGER).exists());
}

#[test]
fn interrupted_batch_resumes_without_losing_the_first_undo() {
    let sandbox = workstation();
    let home = sandbox.home();
    let first = ".gemini/config/hooks.json";
    fs::remove_file(home.join(first)).unwrap();
    let backups = home.join(".local/state/slop/backups");
    fs::create_dir_all(&backups).unwrap();
    fs::set_permissions(&backups, fs::Permissions::from_mode(0o755)).unwrap();
    let preview = install(&sandbox, &["--diff"]);
    refuse(
        &sandbox,
        &["--adopt", code(&preview)],
        "unsafe backup directory",
    );
    assert!(home.join(first).is_file());
    assert_eq!(fs::read(home.join(SOUL)).unwrap(), ORIGINALS[0].1);
    fs::set_permissions(&backups, fs::Permissions::from_mode(0o700)).unwrap();
    let remaining = install(&sandbox, &["--diff"]);
    assert!(!remaining.contains(first));
    install(&sandbox, &["--adopt", code(&remaining)]);
    assert_eq!(install(&sandbox, &["--diff"]).trim(), "no changes");
    install(&sandbox, &["--rollback", first]);
    assert!(!home.join(first).exists());
    for path in CREATED {
        install(&sandbox, &["--rollback", path]);
        assert!(home.join(path).symlink_metadata().is_err());
    }
    for (name, data) in ORIGINALS.iter().filter(|(name, _)| *name != first) {
        install(&sandbox, &["--rollback", name]);
        assert_eq!(fs::read(home.join(name)).unwrap(), *data);
    }
}

#[test]
fn recovery_before_and_after_publication_keeps_the_right_backup() {
    let sandbox = workstation();
    let home = sandbox.home();
    let key = home.join(SOUL);
    let name = key.to_str().unwrap();
    let preview = install(&sandbox, &["--diff", SOUL]);
    install(&sandbox, &["--adopt", code(&preview), SOUL]);
    let first = fs::read(home.join(LEDGER)).unwrap();
    let mut state: serde_json::Value = serde_json::from_slice(&first).unwrap();
    put(home, "dist/orca/bots/demo/SOUL.md", b"later");
    fs::hard_link(&key, home.join("previous")).unwrap();
    install(&sandbox, &[SOUL]);
    let second: serde_json::Value =
        serde_json::from_slice(&fs::read(home.join(LEDGER)).unwrap()).unwrap();
    let undo = &second["undo"][name];
    // Reconstruct the durable intent on either side of the atomic replacement.
    state["intent"] =
        serde_json::json!({"path":name,"expected":undo["installed"],"undo":undo,"managed":true});
    let pending = serde_json::to_vec(&state).unwrap();
    put(home, LEDGER, &pending);
    assert!(install(&sandbox, &["--diff", "--rollback", SOUL]).contains("restore"));
    assert_eq!(fs::read(home.join(LEDGER)).unwrap(), pending);
    install(&sandbox, &[SOUL]);
    install(&sandbox, &["--rollback", SOUL]);
    assert_eq!(fs::read(&key).unwrap(), b"reviewed");
    fs::rename(home.join("previous"), &key).unwrap();
    put(home, LEDGER, &pending);
    install(&sandbox, &["--rollback", SOUL]);
    assert_eq!(fs::read(&key).unwrap(), ORIGINALS[0].1);
}

#[test]
fn codex_uses_the_rendered_decision_and_preserves_local_comments() {
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home();
    put(home, RULES, b"# local");
    put(
        home,
        "dist/codex/rules/permissions.rules",
        br#"prefix_rule(pattern=["job"], decision="allow") # decision="forbidden"
prefix_rule(pattern=["other"], decision="forbidden", justification="deny")
"#,
    );
    let preview = install(&sandbox, &["--diff"]);
    install(&sandbox, &["--adopt", code(&preview)]);
    let rules = fs::read_to_string(home.join(RULES)).unwrap();
    assert!(rules.starts_with("# local\nprefix_rule(pattern=[\"other\"]"));
    assert!(!rules.contains("allow"));
}

#[path = "install/preferences.rs"]
mod preferences;

#[path = "install/bot_actions.rs"]
mod bot_actions;

#[test]
fn diff_only_describes_selected_fields_and_binds_hidden_edits() {
    let sandbox = workstation();
    let home = sandbox.home();
    let source = "dist/claude/bots/bot-settings.json.tmpl";
    put(
        home,
        source,
        br#"{"permissions":{"allow":["Read"],"deny":["Bash(git push *)"]}}"#,
    );
    let preview = || {
        let plain = install(&sandbox, &["--diff", BOT]);
        let json = install(&sandbox, &["--diff", "--json", BOT]);
        let decoded: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded["message"], plain.trim_end());
        assert!(!plain.contains("SENTINEL") && !plain.contains(SOUL));
        plain
    };
    let first = preview();
    assert!(first.contains(&format!("review replacement {BOT}\n")));
    assert!(first.contains("added permissions.allow") && first.contains("Read"));
    assert!(!install(&sandbox, &[BOT]).contains("permissions.allow"));
    put(home, BOT, br#"{"old":"SENTINEL2"}"#);
    refuse(&sandbox, &["--adopt", code(&first), BOT], "review changed");
    assert!(!home.join(LEDGER).exists());
    assert_eq!(fs::read(home.join(BOT)).unwrap(), br#"{"old":"SENTINEL2"}"#);
    put(home, BOT, b"invalid SENTINEL");
    assert!(preview().contains("unavailable"));
    let fresh = preview();
    let report = install(&sandbox, &["--adopt", code(&fresh), BOT]);
    assert!(!report.contains("permissions.allow"));
    assert_eq!(
        fs::read(home.join(BOT)).unwrap(),
        fs::read(home.join(source)).unwrap()
    );
    assert_eq!(fs::read(home.join(SOUL)).unwrap(), ORIGINALS[0].1);
}

#[test]
fn diff_bounds_detail_across_files_and_keeps_paths() {
    let sandbox = workstation();
    let home = sandbox.home();
    let rules = (0..400).map(|i| format!("SENTINEL{i}")).collect::<Vec<_>>();
    let data = serde_json::json!({"permissions":{"allow":rules}}).to_string();
    for bot in ["demo", "other"] {
        put(home, &format!(".orca/bots/{bot}/bot.json"), b"{}");
        put(
            home,
            &format!(".orca/bots/{bot}/.claude/settings.json"),
            data.as_bytes(),
        );
    }
    let second = ".orca/bots/other/.claude/settings.json";
    let preview = install(&sandbox, &["--diff", BOT, second]);
    assert!(preview.contains(BOT) && preview.contains(second) && preview.contains("--adopt "));
    let mut details = preview.lines().filter(|line| line.starts_with("  "));
    assert_eq!(details.nth(512), Some("  summary truncated"));
    assert_eq!(details.next(), None);
    assert_eq!(preview.matches("summary truncated").count(), 1);
    assert!(!preview.contains("SENTINEL"));
    let output = sandbox
        .command(env!("CARGO_BIN_EXE_slop"))
        .args(["install", "drift", BOT])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains(BOT) && !error.contains("permissions.allow"));
}
