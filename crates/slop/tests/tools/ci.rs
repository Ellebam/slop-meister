use serde_json::{Value, json};
use slop_core::api::hex::sha256;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn put(file: &Path, text: &str, mode: u32) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    if mode & 0o111 != 0 {
        return slop_testkit::api::write_program(file, text, mode);
    }
    fs::write(file, text).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn recorded_ci_only_retries_the_failed_job_once() {
    for (provider, remote) in [
        ("gh", "https://github.com/example/project.git"),
        ("glab", "https://gitlab.example.invalid/example/project.git"),
        (
            "az",
            "https://dev.azure.com/example/project/_git/repository",
        ),
    ] {
        let binary = env!("CARGO_BIN_EXE_slop");
        let sandbox = slop_testkit::api::Sandbox::new(Path::new("/usr/bin/false")).unwrap();
        let home = sandbox.home().canonicalize().unwrap();
        let repo = super::confirmed(&home, "task");
        fs::create_dir(repo.join(".slopmeister-tmp")).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", &home)
                .current_dir(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-b", "task"]);
        git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ]);
        git(&["remote", "add", "origin", remote]);
        if provider == "glab" {
            let upstream = "https://gitlab.example.invalid/upstream/project.git";
            git(&["remote", "set-url", "origin", upstream]);
            git(&["remote", "set-url", "--push", "origin", remote]);
        }
        let sha = git(&["rev-parse", "HEAD"]);
        let dir = repo.join(".git/slopmeister-config");
        let receipt = r#"#!/bin/sh
set -eu
test "$*" = "--json workspace check --verify-only $PWD"
printf '{"v":1,"ok":true,"exit_code":0,"result":{"worktree":"%s","verified":true,"task":"task"}}\n' "$PWD"
"#;
        let release = sha256(receipt);
        put(
            &home.join(format!(".local/share/slop/releases/{release}/slop")),
            receipt,
            0o700,
        );
        put(&dir.join("spine.lock.toml"), "fixed", 0o600);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let mut state = json!({"worktree":repo,"directory":false,"task":"task","release":release,"spine_digest":sha256("fixed"),
            "repositories":[],"ship_target":{"remote":remote,"branch":"task"}});
        put(&dir.join("state.json"), &state.to_string(), 0o600);
        put(
            &home.join("provider.cjs"),
            include_str!("../../../slop-tools/tests/ci.cjs"),
            0o600,
        );
        put(
            &home.join(provider),
            &format!("#!/bin/sh\nexec node \"$HOME/provider.cjs\" {provider} \"$@\"\n"),
            0o700,
        );
        let path = std::env::join_paths(
            std::iter::once(home.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let invoke = |extra: &[&str]| {
            sandbox
                .command(binary)
                .env("HOME", &home)
                .env("PATH", &path)
                .env("SLOPMEISTER_SESSION_WORKSPACE", &repo)
                .current_dir(&repo)
                .args(["ci", "rerun", "--run", "7"])
                .args(extra)
                .output()
                .unwrap()
        };
        for (case, status, success, writes) in [
            ("initial", false, true, 1),
            ("attempt", false, false, 0),
            ("foreign", false, false, 0),
            ("uncertain", false, false, 1),
            ("attempt", true, true, 0),
            ("merged", false, true, 1),
            ("dropped", false, true, 1),
            ("dropped-again", false, false, 0),
            ("stopped", false, false, 0),
            ("unread", false, false, 1),
        ] {
            let recorded = case
                .split('-')
                .next()
                .filter(|name| matches!(*name, "dropped" | "stopped"));
            if recorded.is_some() && provider != "gh" {
                continue;
            }
            let attempt = if matches!(case, "attempt" | "dropped-again") {
                2
            } else {
                1
            };
            let data = json!({"recorded":recorded,"first":attempt,"sha":sha,"foreign":case=="foreign","uncertain":case=="uncertain","merged":case=="merged","unread":case=="unread","attempt":attempt});
            fs::write(repo.join("run.json"), data.to_string()).unwrap();
            fs::write(repo.join("writes"), "").unwrap();
            let out = invoke(if status { &["--status"] } else { &[] });
            let stdout = String::from_utf8(out.stdout).unwrap();
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert!(!format!("{stdout}{stderr}").contains("sensitive-provider-diagnostic"));
            assert_eq!(
                out.status.success(),
                success,
                "{provider} {case}: {stderr} {stdout}"
            );
            assert_eq!(
                fs::read_to_string(repo.join("writes"))
                    .unwrap()
                    .lines()
                    .count(),
                writes
            );
            let blocked = stderr.contains("CI RERUN BLOCKED");
            assert_eq!(blocked, !success && case != "unread", "{case}: {stderr}");
            if case == "unread" {
                assert_eq!(out.status.code(), Some(3));
                let last: Value = serde_json::from_str(stdout.lines().last().unwrap()).unwrap();
                assert_eq!(last["result"], "queued");
                assert_eq!(last["next"], "do not start again, read the state");
                assert!(last["status_command"].as_str().unwrap().contains('7'));
                // The next call can read the second attempt and starts nothing.
                let mut data = data;
                data["unread"] = json!(false);
                data["attempt"] = json!(2);
                fs::write(repo.join("run.json"), data.to_string()).unwrap();
                let again = invoke(&[]);
                assert!(String::from_utf8_lossy(&again.stderr).contains("already retried"));
                assert_eq!(
                    fs::read_to_string(repo.join("writes"))
                        .unwrap()
                        .lines()
                        .count(),
                    1
                );
            }
            if success {
                let rows: Vec<Value> = stdout
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                if status {
                    assert_eq!(rows[0]["complete"], true);
                } else {
                    let job = if recorded.is_some() {
                        "install (macos-15, aarch64-apple-darwin)"
                    } else {
                        "flaky"
                    };
                    assert_eq!(rows[1]["requested_jobs"], json!([job]));
                    assert_eq!(rows[2]["jobs"][0]["name"], job);
                }
                let flakes: Vec<_> = rows
                    .iter()
                    .filter_map(|row| row["flaky"].as_str())
                    .collect();
                if recorded.is_some() {
                    assert!(flakes.is_empty());
                } else if provider == "gh" {
                    assert_eq!(flakes, ["tests/a::one[2]", "tests/a::two"]);
                } else {
                    assert_eq!(flakes, ["flaky"]);
                }
                assert!(!repo.join("owned").exists());
            }
        }
        fs::write(repo.join("calls"), "").unwrap();
        let outside = invoke(&["--cwd", home.to_str().unwrap()]);
        assert!(String::from_utf8_lossy(&outside.stderr).contains("outside this session"));
        for change in ["modified", "legacy"] {
            if change == "modified" {
                fs::write(dir.join("spine.lock.toml"), "changed").unwrap();
            } else {
                state.as_object_mut().unwrap().remove("release");
                put(&dir.join("state.json"), &state.to_string(), 0o600);
            }
            let out = invoke(&[]);
            assert!(!out.status.success());
            assert!(String::from_utf8_lossy(&out.stderr).contains("pinned workspace changed"));
        }
        assert!(fs::read(repo.join("calls")).unwrap().is_empty());
    }
}
