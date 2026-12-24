use serde_json::{Value, json};
use slop_testkit::api::Sandbox;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::{Output, Stdio};

const SLOP: &str = env!("CARGO_BIN_EXE_slop");
fn cases() -> Value {
    serde_json::from_str(include_str!("../../../fixtures/security/refusals.json")).unwrap()
}

#[test]
fn proof_conflicts_stop_before_slot_or_repository_allocation() {
    let lab = Sandbox::recording().unwrap();
    let cases = cases();
    for args in cases["proof"].as_array().unwrap() {
        for entry in [&["launch"][..], &["slot", "up"]] {
            let out = lab
                .command(SLOP)
                .arg("--json")
                .args(entry)
                .args(["demo", "demo-proof", "--proof-for", "demo-owner"])
                .args(args.as_array().unwrap().iter().map(|s| s.as_str().unwrap()))
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(2), "{out:?}");
            let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
            let option = &args.as_array().unwrap()[args.as_array().unwrap().len() - 2..];
            let option = match option[0].as_str().unwrap() {
                "--tool" => format!("--tool {}", option[1].as_str().unwrap()),
                name => name.to_owned(),
            };
            assert_eq!(
                reply["error"],
                format!(
                    "--proof-for excludes {option}. Start a new Claude or Codex session without a claim, group or manager"
                ),
                "{args} {entry:?}"
            );
            lab.assert_no_contact();
            assert_eq!(fs::read_dir(lab.home().join("state")).unwrap().count(), 0);
            assert!(!lab.home().join(".local").exists());
        }
    }
}

fn refused(out: Output, code: i32, message: &str) {
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    assert!(out.stdout.is_empty());
    assert_eq!(String::from_utf8(out.stderr).unwrap().trim(), message);
}

#[test]
fn native_privileges_and_environment_are_checked_before_dispatch() {
    let lab = Sandbox::recording().unwrap();
    let mut op = lab.command(SLOP);
    op.env("SLOPMEISTER_SECRET_BROKER", "1");
    let cases = cases();
    for row in cases["service"].as_array().unwrap() {
        let out = lab
            .command(SLOP)
            .env("SLOPMEISTER_SECRET_BROKER", "1")
            .args(
                row[0]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap()),
            )
            .output()
            .unwrap();
        refused(
            out,
            row[1].as_i64().unwrap() as i32,
            row[2].as_str().unwrap(),
        );
    }
    let file = lab.home().join(".config/slop/config.toml");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "[features]\nonepassword = true\n").unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    op.args(["op", "run", "--env-file", "sample.env", "--", "record"]);
    let input = lab.home().join("sample.env");
    for key in cases["reserved"].as_array().unwrap() {
        fs::write(&input, format!("{}=sample\n", key.as_str().unwrap())).unwrap();
        refused(
            op.output().unwrap(),
            1,
            "op: name can alter execution or is reserved by op",
        );
    }
    lab.assert_no_contact();
    fs::write(input, "SAMPLE=sample\n").unwrap();
    assert_eq!(op.status().unwrap().code(), Some(91));
    assert!(lab.home().join("contact").is_file());
}

#[test]
fn native_guards_apply_session_policy_and_protect_linked_memory() {
    let lab = Sandbox::recording().unwrap();
    let home = lab.home();
    let settings = home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(
        &settings,
        slop_policy::api::render(slop_policy::api::Client::Agy, slop_policy::rules::SOURCE)
            .unwrap(),
    )
    .unwrap();
    fs::set_permissions(settings, fs::Permissions::from_mode(0o644)).unwrap();
    let memory = home.join(".codex/memories");
    fs::create_dir_all(&memory).unwrap();
    symlink(&memory, home.join("linked")).unwrap();
    let hook = |name: &str, input: &str| {
        let mut child = lab
            .command(SLOP)
            .args(["hook", name])
            .env(
                "SLOPMEISTER_AGY_DENY",
                json!([
                    "command(slop deliver *)",
                    "command(*/slop deliver *)",
                    "command(slop --json deliver *)",
                    "command(*/slop --json deliver *)",
                    "command(ikarus deliver *)",
                    "command(*/ikarus deliver *)",
                    "command(ikarus --json deliver *)",
                    "command(*/ikarus --json deliver *)"
                ])
                .to_string(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{name} {out:?}");
        if out.stdout.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&out.stdout).unwrap()
        }
    };
    let agy = |line: &str| {
        hook(
            "agy-guard",
            &json!({"cwd":home,"toolCall":{"args":{"CommandLine":line}}}).to_string(),
        )
    };
    for line in cases()["delivery"].as_array().unwrap() {
        let line = line.as_str().unwrap();
        let reply = agy(line);
        let command = line
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(" --push-only");
        assert_eq!(reply["decision"], "deny");
        assert!(
            reply["reason"].as_str().unwrap().contains(command),
            "{reply}"
        );
    }
    for allowed in ["slop doctor", "ikarus doctor"] {
        assert_eq!(agy(allowed)["decision"], "allow");
    }
    for (target, deny) in [("linked/new", true), ("notes", false)] {
        let patch = format!("*** Move to: {target}");
        let event = json!({"cwd":home,"tool_name":"apply_patch","tool_input":{"command":patch}});
        let reply = hook("guard", &event.to_string());
        if deny {
            assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny")
        } else {
            assert!(reply.is_null())
        }
        assert_eq!(
            agy(&format!("apply_patch\n{patch}"))["decision"],
            if deny { "deny" } else { "allow" }
        );
    }
    for name in ["notice", "state"] {
        assert!(hook(name, "{").is_null());
    }
    assert_eq!(hook("agy-guard", "{")["decision"], "deny");
    assert_eq!(fs::read_dir(memory).unwrap().count(), 0);
    lab.assert_no_contact();
}
