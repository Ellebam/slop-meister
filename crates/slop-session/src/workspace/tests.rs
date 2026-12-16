use super::payload::*;
use serde_json::{Value, json};
use std::{fs, path::Path};
#[test]
fn copies_frozen_plot_and_pins_guard_and_budget() {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().canonicalize().unwrap();
    let dist = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../dist")
        .canonicalize()
        .unwrap();
    let binary = ws.join("pinned slop");
    let state = json!({"plot":"slopmeister","worktree":ws,"task":"slopmeister-unit","directory":false,"commit":"allow","shipping":"allow","grants":[],"service_actions":[]});
    let plot: toml::Table = include_str!("../../../../plots/slopmeister/plot.toml")
        .parse()
        .unwrap();
    let files = build(&dist, &binary, &ws, &state, &plot, &ws).unwrap();
    write(&ws, &files).unwrap();
    let read = |path: &str| fs::read_to_string(ws.join(path)).unwrap();
    let body = read("AGENTS.md");
    assert!(
        body.starts_with(
            fs::read_to_string(dist.join("codex/plots/slopmeister.md"))
                .unwrap()
                .trim_end()
        )
    );
    assert_eq!(
        read(".agents/skills/sow/SKILL.md"),
        fs::read_to_string(dist.join("codex/skills/sow/SKILL.md")).unwrap()
    );
    assert!(read(".codex/hooks.json").contains("pinned slop"));
    let data: Value = serde_json::from_str(&read(".claude/access-settings.json")).unwrap();
    assert_eq!(
        data["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"],
        300
    );
    assert!(write(&ws, &files).is_err());
    let mut role = state;
    role["shipping"] = "deny".into();
    role["commit"] = "deny".into();
    role["proof_owner"] = json!({"name":"owner"});
    let proof = build(&dist, &binary, &ws, &role, &plot, &ws).unwrap();
    let access: Value = serde_json::from_slice(&proof[".claude/access-settings.json"].0).unwrap();
    let deny = access["permissions"]["deny"].as_array().unwrap();
    assert!(deny.contains(&json!("Bash(gh issue create *)")));
    assert!(deny.contains(&json!("Bash(/usr/bin/orca-ide terminal send *)")));
    assert!(
        access["permissions"]["ask"]
            .as_array()
            .unwrap()
            .contains(&json!("Bash(git commit *)"))
    );
    let rules = String::from_utf8_lossy(&proof[".codex/rules/permissions.rules"].0);
    assert!(rules.lines().any(
        |r| r.contains(r#"["gh", "issue", "create"]"#) && r.contains(r#"decision="forbidden""#)
    ));
    role["proof_owner"] = Value::Null;
    role["unattended"] = true.into();
    let full = build(&dist, &binary, &ws, &role, &plot, &ws).unwrap();
    let access: Value = serde_json::from_slice(&full[".claude/access-settings.json"].0).unwrap();
    assert!(access["permissions"]["ask"].is_null());
    let rules = String::from_utf8_lossy(&full[".codex/rules/permissions.rules"].0);
    assert!(!rules.contains(r#"decision="prompt""#) && rules.contains(r#"decision="forbidden""#));
}
