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

#[test]
fn host_global_defaults_rules_never_preapprove_bare_writes() {
    use slop_policy::api::{Decision, wrapped_command};
    use std::ffi::OsString;
    let argv = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();

    let claude: serde_json::Value =
        serde_json::from_slice(&render(Client::Claude, SOURCE).unwrap()).unwrap();
    let claude_allow: Vec<&str> = claude["permissions"]["allow"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    let claude_deny: Vec<&str> = claude["permissions"]["deny"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(
        !claude_allow
            .iter()
            .any(|r| r.contains("defaults write") || r.contains("defaults delete"))
    );
    for expected in [
        "Bash(defaults write -g *)",
        "Bash(defaults write -globalDomain *)",
        "Bash(defaults write NSGlobalDomain *)",
        "Bash(defaults delete -g *)",
        "Bash(defaults -currentHost write -g *)",
        "Bash(defaults write *.GlobalPreferences*)",
        "Bash(defaults delete *.GlobalPreferences*)",
    ] {
        assert!(
            claude_deny.contains(&expected),
            "missing claude deny {expected}"
        );
    }

    let codex = String::from_utf8(render(Client::Codex, SOURCE).unwrap()).unwrap();
    assert!(!codex.contains(r#"pattern=["defaults", "write"], decision="allow""#));
    assert!(!codex.contains(r#"pattern=["defaults", "delete"], decision="allow""#));
    assert!(codex.contains(r#"pattern=["defaults", "write", "-g"], decision="forbidden""#));
    assert!(codex.contains("xcrun simctl spawn <udid> defaults write -g"));

    let opencode: serde_json::Value =
        serde_json::from_slice(&render(Client::OpenCode, SOURCE).unwrap()).unwrap();
    let bash = opencode["bash"].as_object().unwrap();
    assert_eq!(bash["defaults write"], "ask");
    assert_eq!(bash["defaults delete"], "ask");
    assert_eq!(bash["defaults write -g *"], "deny");
    assert_eq!(bash["defaults write *.GlobalPreferences*"], "deny");
    assert_eq!(bash["defaults delete *.GlobalPreferences*"], "deny");

    let agy: serde_json::Value =
        serde_json::from_slice(&render(Client::Agy, SOURCE).unwrap()).unwrap();
    let agy_deny: Vec<&str> = agy["permissions"]["deny"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    for expected in [
        "command(defaults write -g)",
        "command(defaults write -globalDomain)",
        "command(defaults write NSGlobalDomain)",
        "command(defaults delete -g)",
        "command(defaults write *.GlobalPreferences*)",
        "command(defaults delete *.GlobalPreferences*)",
    ] {
        assert!(agy_deny.contains(&expected), "missing agy deny {expected}");
    }

    assert_eq!(
        wrapped_command(&argv(&[
            "/usr/bin/defaults",
            "write",
            "-g",
            "AppleLanguages"
        ])),
        Decision::Deny
    );
    assert_eq!(
        wrapped_command(&argv(&[
            "defaults",
            "write",
            "/sim/.GlobalPreferences",
            "AppleLanguages"
        ])),
        Decision::Deny
    );
    assert_eq!(
        wrapped_command(&argv(&[
            "sh",
            "-c",
            "defaults write -g AppleLanguages -array de"
        ])),
        Decision::Deny
    );
    assert_eq!(
        wrapped_command(&argv(&[
            "env",
            "defaults",
            "delete",
            "/sim/.GlobalPreferences.plist",
            "AppleLanguages"
        ])),
        Decision::Deny
    );
    assert_eq!(
        wrapped_command(&argv(&[
            "xcrun",
            "simctl",
            "spawn",
            "1234",
            "defaults",
            "write",
            "-g",
            "AppleLanguages"
        ])),
        Decision::Allow
    );
    assert_eq!(
        wrapped_command(&argv(&["defaults", "read", "-g", "AppleLanguages"])),
        Decision::Allow
    );
}
