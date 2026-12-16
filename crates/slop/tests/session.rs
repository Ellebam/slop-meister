use std::path::Path;
use std::process::Command;

fn compare(python: &[&str], rust: &[&str]) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let run = |program: &Path, args: &[&str]| {
        Command::new(program)
            .args(args)
            .current_dir(root)
            .env("PLOT_DECLARATIONS", root.join("plots"))
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .output()
            .unwrap()
    };
    let expected = run(&root.join("bin/slopmeister"), python);
    let actual = run(Path::new(env!("CARGO_BIN_EXE_slop")), rust);
    assert_eq!(actual, expected, "{rust:?}");
}

#[test]
fn public_plot_queries_match_python() {
    compare(&["plots", "--list"], &["plots", "list"]);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plots");
    for entry in root.read_dir().unwrap() {
        let path = entry.unwrap().path();
        if !path.is_dir() {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        compare(&["plots", name], &["plots", "show", name]);
        for option in ["--tasks", "--commit", "--shipping", "--slots"] {
            compare(&["plots", option, name], &["plots", "show", option, name]);
        }
    }
}

#[test]
fn kickoff_files_and_rules_match_python() {
    compare(&["kickoff", "--rules"], &["kickoff", "rules"]);
    for name in ["minimal", "restatements", "small-fix-freeform"] {
        let path = format!("tests/data/kickoff/{name}.md");
        compare(&["kickoff", &path], &["kickoff", "check", &path]);
    }
}

#[test]
fn slot_inventory_matches_python() {
    compare(&["slots", "status"], &["slot", "status"]);
}

#[test]
fn issue_management_requires_one_explicit_github_remote() {
    let output = Command::new(env!("CARGO_BIN_EXE_slop"))
        .args([
            "claims",
            "backlog",
            "--repo",
            "/nonexistent",
            "--plot",
            "slopmeister",
            "--json",
        ])
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(value["error"].as_str().unwrap().contains("repository"));
}

#[test]
fn launch_validates_before_allocation_including_slot_forwarding() {
    for (args, reason) in [
        (vec!["launch", "demo", "worker"], "session name"),
        (
            vec![
                "launch",
                "demo",
                "demo-proof",
                "--proof-for",
                "demo-owner",
                "--issue-id",
                "17",
            ],
            "proof",
        ),
        (
            vec![
                "launch",
                "demo",
                "demo-proof",
                "--proof-for",
                "demo-owner",
                "--repository",
                "other",
            ],
            "proof",
        ),
        (
            vec!["launch", "repo", "demo", "demo-worker", "--directory"],
            "directory",
        ),
        (
            vec!["launch", "demo", "demo-worker", "--issue-id", "00"],
            "issue identifier",
        ),
        (
            vec![
                "slot",
                "up",
                "demo",
                "demo-worker",
                "--tool",
                "codex",
                "--issue-id",
                "3",
                "--",
                "--sandbox",
                "other",
            ],
            "client",
        ),
        (
            vec![
                "launch",
                "demo",
                "demo-worker",
                "--weekly-update",
                "--weekly-housekeeping",
            ],
            "weekly",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_slop"))
            .env_clear()
            .arg("--json")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?} {output:?}");
        let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(reason),
            "{reply:?}"
        );
    }
}
