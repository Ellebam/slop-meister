use slop_policy::api::{Client, render};

const SOURCE: &str = include_str!("../../../src/permissions.toml");

#[test]
fn codex_and_json_clients_match_the_python_baseline() {
    use std::{fs, path::Path, process::Command};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = tempfile::tempdir().unwrap();
    let script = r#"
from pathlib import Path
import sys
sys.path.insert(0, ".")
from slopmeister.render.settings import render_settings
render_settings(Path("src"), Path(sys.argv[1]), [])
"#;
    let status = Command::new("python3")
        .args(["-I", "-S", "-B", "-c", script])
        .arg(out.path())
        .current_dir(&root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", out.path())
        .status()
        .unwrap();
    assert!(status.success(), "Python policy renderer failed");

    for (client, path) in [
        (Client::Codex, "codex/rules/permissions.rules"),
        (Client::Claude, "claude/settings.json"),
        (Client::OpenCode, "opencode/permission.json"),
        (Client::Agy, "agy/settings.json"),
    ] {
        let baseline = fs::read(root.join("dist").join(path)).unwrap();
        let python = fs::read(out.path().join(path)).unwrap();
        let rust = render(client, SOURCE).unwrap();
        for (name, bytes) in [("Python", python), ("Rust", rust)] {
            let mismatch = bytes.iter().zip(&baseline).position(|(a, b)| a != b);
            assert_eq!(mismatch, None, "{name} first unequal byte in {path}");
            assert_eq!(bytes.len(), baseline.len(), "{name} length of {path}");
        }
    }
}

#[test]
fn reject_invalid_contract() {
    for (before, after) in [
        (r#"decision = "allow""#, r#"decision = "unknown""#),
        ("why = \"Reading GitHub", "reason = \"Reading GitHub"),
        ("gh issue view", "gh issue list"),
        ("gh issue view", "gh ; view"),
        ("deny_tokens = [\"--with-variables\"]", "deny_tokens = []"),
        ("allow_unless = ", "ask_when = [\"-x\"]\nallow_unless = "),
        ("remote_write = true", "unknown_role = true"),
        ("terminal_input = true", "terminal_input = 1"),
        (
            "decision = \"deny\"",
            "decision = \"deny\"\ndeny_tokens = [\"flag\"]",
        ),
        ("ask_when = [\"--method\"", "ask_when = [\"bad flag\""),
        (
            "refuse_without_review = [\"--method\"",
            "refuse_without_review = [\"\"",
        ),
        (
            "self_release = { prefixes = [",
            "self_release = { prefix = \"other\", prefixes = [",
        ),
        (
            "ci_rerun = { decision = \"allow\"",
            "ci_rerun = { decision = \"deny\"",
        ),
        (
            "service_read = { decision = \"allow\"",
            "service_read = { decision = \"needs_intent\"",
        ),
        ("jira-write", "missing-write"),
        ("~/.codex/memories\"", "../tmp\""),
    ] {
        let invalid = SOURCE.replacen(before, after, 1);
        assert_ne!(invalid, SOURCE);
        assert!(render(Client::Codex, &invalid).is_err(), "{before}");
    }
}
