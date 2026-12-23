use super::*;
use serde_json::{Value, json};
#[cfg(target_os = "linux")]
use slop_testkit::api::write_program;
use std::process::Command;

const BOT: &str = ".orca/bots/sample";

#[cfg(target_os = "linux")]
fn program(home: &Path, name: &str, data: &[u8]) {
    write_program(&home.join(name), data, 0o700);
}

fn setup(tool: &str) -> Sandbox {
    let s = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let h = s.home();
    put(h, ".config/slop/host", b"test\n");
    put(
        h,
        ".config/slop/config.toml",
        b"[features]\nonepassword=true\nservice_actions=true\n",
    );
    put(
        h,
        ".config/slop/overlay/bots.toml",
        format!(
            r#"version=1
global="job.md"
shared="plots/home/orca/bots/bot.md"
[[bots]]
name="Sample"
host="test"
role="plot"
plots=["demo","second"]
skills=[]
tool="{tool}"
model="default"
job="job.md"
"#
        )
        .as_bytes(),
    );
    fs::set_permissions(
        h.join(".config/slop/overlay"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    put(h, ".config/slop/overlay/job.md", b"Look up issues.");
    let agent = if tool == "agy" { "antigravity" } else { tool };
    put(
        h,
        &format!("{BOT}/bot.json"),
        json!({"id":"registered","name":"Sample","agent":agent})
            .to_string()
            .as_bytes(),
    );
    put(h, "dist/claude/skills/demo/SKILL.md", b"skill");
    for hook in ["bot-housekeeping-hook.sh", "notes-after-compaction.sh"] {
        put(h, &format!("plots/home/claude/{hook}"), b"hook");
    }
    stage_settings(
        h,
        &[
            "claude/bots/bot-settings.json.tmpl",
            "claude/settings.json",
            "agy/settings.json",
            "codex/rules/permissions.rules",
            "opencode/permission.json",
        ],
    );
    put(
        h,
        "private/token",
        b"OP_SERVICE_ACCOUNT_TOKEN=ops_synthetic\n",
    );
    fs::set_permissions(h.join("private"), fs::Permissions::from_mode(0o700)).unwrap();
    for plot in ["demo", "second"] {
        let actions = if plot == "demo" {
            "'jira-read','confluence-read','asc-read','jira-write'"
        } else {
            "'jira-read'"
        };
        put(
            h,
            &format!(".config/slop/overlay/plots/{plot}/plot.toml"),
            format!("[target]\nservice_actions=[{actions}]").as_bytes(),
        );
        for action in ["jira-read", "confluence-read", "asc-read"] {
            let mut profile = json!({"plot":plot,"action":action,"account_id":"a".repeat(26),"vault_id":"b".repeat(26),"vault_name":"Example","token_file":h.join("private/token")});
            let fields = if action == "asc-read" {
                json!({"app_id":"1","issuer_ref":"op://Example/App/issuer","key_ref":"op://Example/App/key","key_id_ref":"op://Example/App/id"})
            } else if action == "jira-read" {
                json!({"origin":format!("https://{plot}.invalid"),"expected_user":"reader","pat_ref":"op://Example/Item/field","backlog_jql":"project = DEMO ORDER BY key ASC"})
            } else {
                json!({"origin":format!("https://{plot}.invalid"),"expected_user":"reader","pat_ref":"op://Example/Item/field"})
            };
            profile
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            put(
                h,
                &format!(".config/slopmeister/access/{plot}/{action}.json"),
                profile.to_string().as_bytes(),
            );
        }
    }
    s
}

fn install(s: &Sandbox, args: &[&str]) -> String {
    run_install(s.command(binary::slop(s)), args)
}

fn cli(s: &Sandbox) -> Command {
    let mut cmd = s.command(binary::slop(s));
    cmd.current_dir(s.home().join(BOT))
        .env("ORCA_AGENT_SESSION_ID", "chat")
        .arg("action");
    cmd
}

fn refused(cmd: &mut Command, reason: &str) {
    let out = cmd.output().unwrap();
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(reason),
        "{out:?}"
    );
}

#[test]
fn shared_actions_keep_accounts_distinct() {
    let s = setup("codex");
    let h = s.home();
    let path = format!("{BOT}/.slop/bot.json");
    fs::remove_file(h.join(".config/slopmeister/access/second/jira-read.json")).unwrap();
    install(&s, &["--diff"]);
    assert!(!h.join(&path).exists());
    install(&s, &[]);
    install(&s, &[]);
    let data: Value = serde_json::from_slice(&fs::read(h.join(&path)).unwrap()).unwrap();
    assert_eq!(data["actions"]["jira-read"].as_object().unwrap().len(), 2);
    assert!(data["actions"].get("jira-write").is_none());
    refused(
        cli(&s).args(["jira-read", "--issue", "DEMO-1"]),
        "PLOT_REQUIRED",
    );
    for plot in ["second", "unknown", "../demo"] {
        refused(
            cli(&s).args(["jira-read", "--plot", plot, "--issue", "DEMO-1"]),
            "CONFIG_INVALID",
        );
    }
    refused(
        cli(&s).args(["jira-read", "--plot", "demo", "--plot", "second"]),
        "ARGUMENTS_NOT_SUPPORTED",
    );
    refused(
        cli(&s).env_remove("ORCA_AGENT_SESSION_ID").arg("jira-read"),
        "unverified bot home: missing or invalid chat session id",
    );
    install(&s, &["--rollback", &path]);
    assert!(!h.join(&path).exists());
    refused(
        cli(&s).arg("jira-read"),
        "unverified bot home: .slop/bot.json is missing or unsafe",
    );
}

#[test]
fn bot_home_refusal_names_unverified_part() {
    let s = setup("claude");
    let h = s.home();
    install(&s, &[]);
    let bot_dir = h.join(BOT);
    let record = bot_dir.join("bot.json");
    let orig_record = fs::read(&record).unwrap();
    let profile = bot_dir.join(".slop/bot.json");
    let orig_profile = fs::read(&profile).unwrap();

    refused(
        cli(&s).current_dir(bot_dir.join(".slop")).arg("jira-read"),
        "unverified bot home: current directory is not a bot home",
    );
    refused(
        cli(&s)
            .env("ORCA_AGENT_SESSION_ID", "bad/id")
            .arg("jira-read"),
        "unverified bot home: missing or invalid chat session id",
    );
    for (body, reason) in [
        (
            r#"{"id":"wrong","name":"Sample","agent":"claude"}"#,
            "bot id mismatch",
        ),
        (
            r#"{"id":"registered","name":"Other","agent":"claude"}"#,
            "bot name mismatch",
        ),
        (
            r#"{"id":"registered","name":"Sample","agent":"bogus"}"#,
            "unsupported bot agent",
        ),
    ] {
        fs::write(&record, body).unwrap();
        refused(
            cli(&s).args(["jira-read", "--plot", "demo", "--backlog"]),
            reason,
        );
    }
    fs::write(&record, &orig_record).unwrap();
    put(h, ".config/slop/host", b"other\n");
    refused(
        cli(&s).args(["jira-read", "--plot", "demo", "--backlog"]),
        "bot host mismatch",
    );
    put(h, ".config/slop/host", b"test\n");
    fs::write(&profile, [orig_profile.as_slice(), b" "].concat()).unwrap();
    refused(
        cli(&s).args(["jira-read", "--plot", "demo", "--backlog"]),
        "install ledger digest mismatch",
    );
    fs::write(&profile, &orig_profile).unwrap();
}

#[test]
fn installed_lookups_on_each_tool() {
    for tool in ["claude", "agy", "codex", "opencode"] {
        let s = setup(tool);
        let h = s.home();
        install(&s, &[]);
        let record = h.join(BOT).join("bot.json");
        let mut data: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        data["agent"] = json!(if tool == "claude" { "codex" } else { "claude" });
        fs::write(&record, serde_json::to_vec(&data).unwrap()).unwrap();
        let settings = match tool {
            "claude" => ".orca/bots/sample/.claude/settings.json",
            "agy" => ".gemini/antigravity-cli/settings.json",
            "codex" => ".codex/rules/permissions.rules",
            _ => ".config/opencode/permission.json",
        };
        let text = fs::read_to_string(h.join(settings))
            .unwrap()
            .replace(r#"", ""#, " ");
        for command in [
            "slop action jira-read",
            "slop action confluence-read",
            "slop action asc-read",
            "az repos pr show",
            "az pipelines build list",
            "op run",
            "op read",
            "op run --no-masking",
        ] {
            assert!(text.contains(command), "{tool} missing {command}");
        }
        assert!(!text.contains("-read/entry.py") && !text.contains("az repos pr create"));
        for action in ["asc-read", "confluence-read"] {
            refused(
                cli(&s).args([action, "--invalid"]),
                "ARGUMENTS_NOT_SUPPORTED",
            );
        }
        refused(cli(&s).arg("jira-write"), "NATIVE_APPROVAL_REQUIRED");
        #[cfg(target_os = "linux")]
        lookup(&s);
    }
}

#[cfg(target_os = "linux")]
fn lookup(s: &Sandbox) {
    // Use fixed production paths inside a network-free namespace.
    let h = s.home();
    program(
        h,
        "provider",
        br#"#!/bin/sh
set -eu
test "$OP_BIOMETRIC_UNLOCK_ENABLED" = false
test "$OP_SERVICE_ACCOUNT_TOKEN" = ops_synthetic
case "$1" in
user) echo '{"type":"SERVICE_ACCOUNT","state":"ACTIVE","id":"aaaaaaaaaaaaaaaaaaaaaaaaaa"}';;
vault) echo '[{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbb","name":"Example"}]';;
run) shift 2; export JIRA_PAT=synthetic-pat; exec "$@";;
*) exit 7;;
esac
"#,
    );
    program(
        h,
        "transport",
        br#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'curl OpenSSL/3 https'; exit 0; fi
cat <&2 >/dev/null
for url do :; done
case "$url" in
https://second.invalid/rest/api/2/myself) echo -n '{"name":"reader"}200';;
https://second.invalid/rest/api/2/issue/DEMO-1*) echo -n '{"key":"DEMO-1","fields":{"issuelinks":[{"type":{"inward":"is blocked by","outward":"blocks"},"inwardIssue":{"key":"DEMO-2"}}]}}200';;
https://second.invalid/rest/api/2/search*key%20in%20%28DEMO-2%29*) echo -n '{"issues":[{"key":"DEMO-2","fields":{}}]}200';;
https://second.invalid/rest/api/2/search*maxResults=5*) echo -n '{"issues":[{"key":"DEMO-1","fields":{}}]}200';;
https://demo.invalid/rest/api/2/myself) echo -n '{"name":"wrong-user"}200';;
https://demo.invalid/rest/api/user/current) echo -n '{"username":"reader","type":"known"}200';;
https://demo.invalid/rest/api/content/123*) echo -n '{"id":"123","version":{"number":1}}200';;
*) exit 8;;
esac
"#,
    );
    let results = h.join("results");
    fs::create_dir(&results).unwrap();
    for (args, expected) in [
        (
            &["jira-read", "--plot", "second", "--issue", "DEMO-1"][..],
            "JIRA_CONTEXT_PASS",
        ),
        (
            &["jira-read", "--plot", "second", "--backlog", "--limit", "5"][..],
            "JIRA_CONTEXT_PASS",
        ),
        (
            &[
                "jira-read",
                "--plot",
                "second",
                "--issue",
                "DEMO-1",
                "--related",
                "links",
            ][..],
            "JIRA_CONTEXT_PASS",
        ),
        (
            &["confluence-read", "--page", "123"][..],
            "CONFLUENCE_FETCH_PASS",
        ),
    ] {
        let out = s
            .command("/usr/bin/bwrap")
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .args([
                "--unshare-all",
                "--die-with-parent",
                "--new-session",
                "--ro-bind",
                "/usr",
                "/usr",
                "--symlink",
                "usr/bin",
                "/bin",
                "--symlink",
                "usr/lib",
                "/lib",
                "--symlink",
                "usr/lib64",
                "/lib64",
                "--tmpfs",
                "/usr/bin",
                "--ro-bind",
                "/usr/bin/sh",
                "/usr/bin/sh",
                "--ro-bind",
                "/usr/bin/env",
                "/usr/bin/env",
                "--ro-bind",
                "/usr/bin/cat",
                "/usr/bin/cat",
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--bind",
            ])
            .arg(&results)
            .arg("/tmp")
            .arg("--ro-bind")
            .arg(h)
            .arg(h)
            .arg("--ro-bind")
            .arg(h.join("provider"))
            .arg("/usr/bin/op")
            .arg("--ro-bind")
            .arg(h.join("transport"))
            .arg("/usr/bin/curl")
            .arg("--ro-bind")
            .arg(binary::slop(s))
            .args(["/slop", "--chdir"])
            .arg(h.join(BOT))
            .args(["--", "/slop", "action"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(receipt["result"], expected);
        let file = results.join(
            receipt["result_file"]
                .as_str()
                .unwrap()
                .strip_prefix("/tmp/")
                .unwrap(),
        );
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let data: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(data["result"], expected);
        if args.contains(&"--related") {
            assert_eq!(data["related"]["issues"][0]["key"], "DEMO-2");
        }
    }
    // Provider errors are surfaced instead of collapsed into bare ACTION_FAILED.
    let mismatch = s
        .command("/usr/bin/bwrap")
        .env("ORCA_AGENT_SESSION_ID", "chat")
        .args([
            "--unshare-all",
            "--die-with-parent",
            "--new-session",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/bin",
            "/bin",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--tmpfs",
            "/usr/bin",
            "--ro-bind",
            "/usr/bin/sh",
            "/usr/bin/sh",
            "--ro-bind",
            "/usr/bin/env",
            "/usr/bin/env",
            "--ro-bind",
            "/usr/bin/cat",
            "/usr/bin/cat",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--bind",
        ])
        .arg(&results)
        .arg("/tmp")
        .arg("--ro-bind")
        .arg(h)
        .arg(h)
        .arg("--ro-bind")
        .arg(h.join("provider"))
        .arg("/usr/bin/op")
        .arg("--ro-bind")
        .arg(h.join("transport"))
        .arg("/usr/bin/curl")
        .arg("--ro-bind")
        .arg(binary::slop(s))
        .args(["/slop", "--chdir"])
        .arg(h.join(BOT))
        .args([
            "--",
            "/slop",
            "action",
            "jira-read",
            "--plot",
            "demo",
            "--issue",
            "DEMO-1",
        ])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    assert_eq!(
        String::from_utf8_lossy(&mismatch.stderr).trim(),
        "IDENTITY_MISMATCH"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bot_read_failures_name_cause_class_without_leaking_stderr() {
    let s = setup("claude");
    let h = s.home();
    install(&s, &[]);
    program(
        h,
        "transport",
        br#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'curl OpenSSL/3 https'; exit 0; fi
exit 8
"#,
    );
    let results = h.join("results");
    fs::create_dir(&results).unwrap();

    for (run_branch, expected) in [
        (
            r#"echo '[ERROR] 429 rate limit exceeded ops_secret_leak' >&2; exit 1"#,
            "ACTION_FAILED: 1Password CLI rate limited",
        ),
        (
            r#"echo '[ERROR] "JIRA_PAT" could not be found ops_secret_leak' >&2; exit 1"#,
            "ACTION_FAILED: 1Password item or vault not found",
        ),
        (
            // Wrapping stdin in a pipe simulates an op run that does not pass the raw Unix socket.
            r#"shift 2; export JIRA_PAT=synthetic-pat; cat | "$@""#,
            "ACTION_FAILED: supervisor peer socket check failed: not a socket",
        ),
    ] {
        program(
            h,
            "provider",
            format!(
                r#"#!/bin/sh
set -eu
case "$1" in
user) echo '{{"type":"SERVICE_ACCOUNT","state":"ACTIVE","id":"aaaaaaaaaaaaaaaaaaaaaaaaaa"}}';;
vault) echo '[{{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbb","name":"Example"}}]' ;;
run) {run_branch};;
*) exit 7;;
esac
"#
            )
            .as_bytes(),
        );
        let out = s
            .command("/usr/bin/bwrap")
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .args([
                "--unshare-all",
                "--die-with-parent",
                "--new-session",
                "--ro-bind",
                "/usr",
                "/usr",
                "--symlink",
                "usr/bin",
                "/bin",
                "--symlink",
                "usr/lib",
                "/lib",
                "--symlink",
                "usr/lib64",
                "/lib64",
                "--tmpfs",
                "/usr/bin",
                "--ro-bind",
                "/usr/bin/sh",
                "/usr/bin/sh",
                "--ro-bind",
                "/usr/bin/env",
                "/usr/bin/env",
                "--ro-bind",
                "/usr/bin/cat",
                "/usr/bin/cat",
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--bind",
            ])
            .arg(&results)
            .arg("/tmp")
            .arg("--ro-bind")
            .arg(h)
            .arg(h)
            .arg("--ro-bind")
            .arg(h.join("provider"))
            .arg("/usr/bin/op")
            .arg("--ro-bind")
            .arg(h.join("transport"))
            .arg("/usr/bin/curl")
            .arg("--ro-bind")
            .arg(binary::slop(&s))
            .args(["/slop", "--chdir"])
            .arg(h.join(BOT))
            .args([
                "--",
                "/slop",
                "action",
                "jira-read",
                "--plot",
                "second",
                "--issue",
                "DEMO-1",
            ])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(err.trim(), expected, "{out:?}");
        assert!(!err.contains("ops_secret_leak"));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn worker_reads_survive_release_switch() {
    use slop_core::api::{hex, release::Digest};
    let s = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let h = s.home();
    put(
        h,
        ".config/slop/config.toml",
        b"[features]\nonepassword=true\nservice_actions=true\n",
    );
    put(
        h,
        "private/token",
        b"OP_SERVICE_ACCOUNT_TOKEN=ops_synthetic\n",
    );
    fs::set_permissions(h.join("private"), fs::Permissions::from_mode(0o700)).unwrap();

    // Stage two distinct stripped release binaries: R1 (session pin) and R2 (post-update).
    let base = binary::slop(&s);
    let r1_digest = Digest::of(&base).unwrap();
    let r1_dir = h
        .join(".local/share/slop/releases")
        .join(r1_digest.as_str());
    fs::create_dir_all(&r1_dir).unwrap();
    for rel in [
        ".local",
        ".local/share",
        ".local/share/slop",
        ".local/share/slop/releases",
    ] {
        fs::set_permissions(h.join(rel), fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::set_permissions(&r1_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let r1_bin = r1_dir.join("slop");
    write_program(&r1_bin, fs::read(&base).unwrap(), 0o755);

    let mut r2_bytes = fs::read(&base).unwrap();
    r2_bytes.extend_from_slice(b"\n#release-2-pad\n");
    let r2_tmp = h.join("r2.tmp");
    write_program(&r2_tmp, &r2_bytes, 0o755);
    let r2_digest = Digest::of(&r2_tmp).unwrap();
    assert_ne!(r1_digest, r2_digest);
    let r2_dir = h
        .join(".local/share/slop/releases")
        .join(r2_digest.as_str());
    fs::create_dir_all(&r2_dir).unwrap();
    fs::set_permissions(&r2_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let r2_bin = r2_dir.join("slop");
    fs::rename(&r2_tmp, &r2_bin).unwrap();

    // Prepare a confirmed worker session pinned to R1.
    let ws = h.join("work/demo-worker");
    let cfg_dir = ws.join(".slopmeister-config");
    let action_rel = ".claude/service-actions/jira-read/config.json";
    let action_path = ws.join(action_rel);
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all(action_path.parent().unwrap()).unwrap();
    let profile = json!({
        "plot": "demo",
        "action": "jira-read",
        "account_id": "a".repeat(26),
        "vault_id": "b".repeat(26),
        "vault_name": "Example",
        "token_file": h.join("private/token"),
        "origin": "https://demo.invalid",
        "expected_user": "reader",
        "pat_ref": "op://Example/Item/field",
        "backlog_jql": "project = DEMO ORDER BY key ASC"
    });
    let profile_bytes = serde_json::to_vec(&profile).unwrap();
    fs::write(&action_path, &profile_bytes).unwrap();
    fs::set_permissions(&action_path, fs::Permissions::from_mode(0o400)).unwrap();
    let state = json!({
        "plot": "demo",
        "worktree": ws,
        "task": "demo-worker",
        "run": "worker",
        "release": r1_digest.as_str(),
        "service_actions": ["jira-read"],
        "files": { action_rel: [hex::sha256(&profile_bytes), 0o400] }
    });
    let state_path = cfg_dir.join("state.json");
    fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();
    fs::set_permissions(&state_path, fs::Permissions::from_mode(0o600)).unwrap();
    let launch_dir = h.join(".local/state/slop/launch");
    fs::create_dir_all(&launch_dir).unwrap();
    fs::set_permissions(&launch_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let launch_file = launch_dir.join(format!(
        "{}.json",
        hex::sha256(ws.as_os_str().as_encoded_bytes())
    ));
    let identity = json!({
        "version": 1,
        "state": "confirmed",
        "workspace": ws,
        "task": "demo-worker",
        "tool": "claude",
        "session_id": "01234567-89ab-cdef-0123-456789abcdef"
    });
    fs::write(&launch_file, serde_json::to_vec(&identity).unwrap()).unwrap();
    fs::set_permissions(&launch_file, fs::Permissions::from_mode(0o600)).unwrap();

    program(
        h,
        "provider",
        br#"#!/bin/sh
set -eu
case "$1" in
user) echo '{"type":"SERVICE_ACCOUNT","state":"ACTIVE","id":"aaaaaaaaaaaaaaaaaaaaaaaaaa"}';;
vault) echo '[{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbb","name":"Example"}]';;
run) shift 2; export JIRA_PAT=synthetic-pat; exec "$@";;
*) exit 7;;
esac
"#,
    );
    program(
        h,
        "transport",
        br#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'curl OpenSSL/3 https'; exit 0; fi
cat <&2 >/dev/null
for url do :; done
case "$url" in
https://demo.invalid/rest/api/2/myself) echo -n '{"name":"reader"}200';;
https://demo.invalid/rest/api/2/issue/DEMO-1*) echo -n '{"key":"DEMO-1","fields":{"issuelinks":[]}}200';;
https://demo.invalid/rest/api/2/search*) echo -n '{"issues":[{"key":"DEMO-1","fields":{}}]}200';;
*) exit 8;;
esac
"#,
    );
    let results = h.join("results");
    fs::create_dir(&results).unwrap();
    let scratch = ws.join(".slopmeister-tmp");
    let elsewhere = h.join("elsewhere");
    for dir in [&scratch, &elsewhere] {
        fs::create_dir(dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }

    let run_read = |bin: &Path, args: &[&str]| {
        s.command("/usr/bin/bwrap")
            .env("SLOPMEISTER_SESSION_WORKSPACE", &ws)
            .args([
                "--unshare-all",
                "--die-with-parent",
                "--new-session",
                "--ro-bind",
                "/usr",
                "/usr",
                "--symlink",
                "usr/bin",
                "/bin",
                "--symlink",
                "usr/lib",
                "/lib",
                "--symlink",
                "usr/lib64",
                "/lib64",
                "--tmpfs",
                "/usr/bin",
                "--ro-bind",
                "/usr/bin/sh",
                "/usr/bin/sh",
                "--ro-bind",
                "/usr/bin/env",
                "/usr/bin/env",
                "--ro-bind",
                "/usr/bin/cat",
                "/usr/bin/cat",
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--bind",
            ])
            .arg(&results)
            .arg("/tmp")
            .arg("--ro-bind")
            .arg(h)
            .arg(h)
            .arg("--bind")
            .args([
                scratch.canonicalize().unwrap(),
                scratch.canonicalize().unwrap(),
            ])
            .arg("--ro-bind")
            .arg(h.join("provider"))
            .arg("/usr/bin/op")
            .arg("--ro-bind")
            .arg(h.join("transport"))
            .arg("/usr/bin/curl")
            .arg("--chdir")
            .arg(&ws)
            .arg("--")
            .arg(bin)
            .arg("action")
            .args(args)
            .output()
            .unwrap()
    };

    // 1. Read with launch-pinned R1 passes.
    let first = run_read(&r1_bin, &["jira-read", "--issue", "DEMO-1"]);
    assert!(first.status.success(), "{first:?}");
    let r: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(r["result"], "JIRA_CONTEXT_PASS");
    // The result goes with the workspace.
    let file = Path::new(r["result_file"].as_str().unwrap());
    assert!(file.starts_with(&scratch), "{r}");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);

    // 2. Repeated reads in the same session via updated R2 re-exec verified R1 and keep passing.
    for args in [
        &["jira-read", "--backlog", "--limit", "5"][..],
        &["jira-read", "--issue", "DEMO-1", "--related", "links"][..],
    ] {
        let out = run_read(&r2_bin, args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        let r: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(r["result"], "JIRA_CONTEXT_PASS");
    }

    // 3. A group-writable release ancestor directory refuses re-exec.
    fs::set_permissions(
        h.join(".local/share/slop/releases"),
        fs::Permissions::from_mode(0o770),
    )
    .unwrap();
    let bad_ancestor = run_read(&r2_bin, &["jira-read", "--issue", "DEMO-1"]);
    assert!(!bad_ancestor.status.success());
    assert!(
        String::from_utf8_lossy(&bad_ancestor.stderr)
            .contains("CONFIG_INVALID: launch release changed"),
        "{bad_ancestor:?}"
    );
    fs::set_permissions(
        h.join(".local/share/slop/releases"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();

    // 4. A link in place of the scratch folder receives no result.
    fs::remove_dir_all(&scratch).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &scratch).unwrap();
    let linked = run_read(&r2_bin, &["jira-read", "--issue", "DEMO-1"]);
    assert!(linked.status.success(), "{linked:?}");
    let r: Value = serde_json::from_slice(&linked.stdout).unwrap();
    assert!(
        r["result_file"].as_str().unwrap().starts_with("/tmp/"),
        "{r}"
    );
    assert_eq!(elsewhere.read_dir().unwrap().count(), 0);

    // 5. When the pinned release is missing, refuse with a clear message naming what is invalid.
    fs::remove_file(&r1_bin).unwrap();
    let missing = run_read(&r2_bin, &["jira-read", "--issue", "DEMO-1"]);
    assert!(!missing.status.success());
    let err = String::from_utf8_lossy(&missing.stderr);
    assert!(
        err.contains("CONFIG_INVALID: launch release changed"),
        "{err}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn agy_worker_reads_verify_config_and_survive_release_switch() {
    use slop_core::api::{hex, release::Digest};
    let s = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let h = s.home();
    put(
        h,
        ".config/slop/config.toml",
        b"[features]\nonepassword=true\nservice_actions=true\n",
    );
    put(
        h,
        "private/token",
        b"OP_SERVICE_ACCOUNT_TOKEN=ops_synthetic\n",
    );
    fs::set_permissions(h.join("private"), fs::Permissions::from_mode(0o700)).unwrap();

    let base = binary::slop(&s);
    let r1_digest = Digest::of(&base).unwrap();
    let r1_dir = h
        .join(".local/share/slop/releases")
        .join(r1_digest.as_str());
    fs::create_dir_all(&r1_dir).unwrap();
    for rel in [
        ".local",
        ".local/share",
        ".local/share/slop",
        ".local/share/slop/releases",
    ] {
        fs::set_permissions(h.join(rel), fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::set_permissions(&r1_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let r1_bin = r1_dir.join("slop");
    write_program(&r1_bin, fs::read(&base).unwrap(), 0o755);

    let mut r2_bytes = fs::read(&base).unwrap();
    r2_bytes.extend_from_slice(b"\n#agy-release-2\n");
    let r2_tmp = h.join("r2.tmp");
    write_program(&r2_tmp, &r2_bytes, 0o755);
    let r2_digest = Digest::of(&r2_tmp).unwrap();
    let r2_dir = h
        .join(".local/share/slop/releases")
        .join(r2_digest.as_str());
    fs::create_dir_all(&r2_dir).unwrap();
    fs::set_permissions(&r2_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let r2_bin = r2_dir.join("slop");
    fs::rename(&r2_tmp, &r2_bin).unwrap();

    let ws = h.join("work/demo-agy");
    let cfg_dir = ws.join(".slopmeister-config");
    let action_rel = ".agents/service-actions/agy/jira-read/config.json";
    let action_path = ws.join(action_rel);
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all(action_path.parent().unwrap()).unwrap();
    let profile = json!({
        "plot": "demo",
        "action": "jira-read",
        "account_id": "a".repeat(26),
        "vault_id": "b".repeat(26),
        "vault_name": "Example",
        "token_file": h.join("private/token"),
        "origin": "https://demo.invalid",
        "expected_user": "reader",
        "pat_ref": "op://Example/Item/field"
    });
    let profile_bytes = serde_json::to_vec(&profile).unwrap();
    fs::write(&action_path, &profile_bytes).unwrap();
    fs::set_permissions(&action_path, fs::Permissions::from_mode(0o400)).unwrap();
    let state = json!({
        "plot": "demo",
        "worktree": ws,
        "task": "demo-agy",
        "tool": "agy",
        "run": "worker",
        "release": r1_digest.as_str(),
        "service_actions": ["jira-read"],
        "files": { action_rel: [hex::sha256(&profile_bytes), 0o400] }
    });
    let state_path = cfg_dir.join("state.json");
    fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();
    fs::set_permissions(&state_path, fs::Permissions::from_mode(0o600)).unwrap();
    let launch_dir = h.join(".local/state/slop/launch");
    fs::create_dir_all(&launch_dir).unwrap();
    fs::set_permissions(&launch_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let launch_file = launch_dir.join(format!(
        "{}.json",
        hex::sha256(ws.as_os_str().as_encoded_bytes())
    ));
    let write_identity = |tool: &str| {
        let identity = json!({
            "version": 1,
            "state": "confirmed",
            "workspace": ws,
            "task": "demo-agy",
            "tool": tool,
            "session_id": "01234567-89ab-cdef-0123-456789abcdef"
        });
        fs::write(&launch_file, serde_json::to_vec(&identity).unwrap()).unwrap();
        fs::set_permissions(&launch_file, fs::Permissions::from_mode(0o600)).unwrap();
    };
    write_identity("agy");

    program(
        h,
        "provider",
        br#"#!/bin/sh
set -eu
case "$1" in
user) echo '{"type":"SERVICE_ACCOUNT","state":"ACTIVE","id":"aaaaaaaaaaaaaaaaaaaaaaaaaa"}';;
vault) echo '[{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbb","name":"Example"}]';;
run) shift 2; export JIRA_PAT=synthetic-pat; exec "$@";;
*) exit 7;;
esac
"#,
    );
    program(
        h,
        "transport",
        br#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'curl OpenSSL/3 https'; exit 0; fi
cat <&2 >/dev/null
for url do :; done
case "$url" in
https://demo.invalid/rest/api/2/myself) echo -n '{"name":"reader"}200';;
https://demo.invalid/rest/api/2/issue/DEMO-1*) echo -n '{"key":"DEMO-1","fields":{"issuelinks":[]}}200';;
*) exit 8;;
esac
"#,
    );
    let results = h.join("results");
    fs::create_dir(&results).unwrap();

    let run_read = |bin: &Path| {
        s.command("/usr/bin/bwrap")
            .env("SLOPMEISTER_SESSION_WORKSPACE", &ws)
            .args([
                "--unshare-all",
                "--die-with-parent",
                "--new-session",
                "--ro-bind",
                "/usr",
                "/usr",
                "--symlink",
                "usr/bin",
                "/bin",
                "--symlink",
                "usr/lib",
                "/lib",
                "--symlink",
                "usr/lib64",
                "/lib64",
                "--tmpfs",
                "/usr/bin",
                "--ro-bind",
                "/usr/bin/sh",
                "/usr/bin/sh",
                "--ro-bind",
                "/usr/bin/env",
                "/usr/bin/env",
                "--ro-bind",
                "/usr/bin/cat",
                "/usr/bin/cat",
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--bind",
            ])
            .arg(&results)
            .arg("/tmp")
            .arg("--ro-bind")
            .arg(h)
            .arg(h)
            .arg("--ro-bind")
            .arg(h.join("provider"))
            .arg("/usr/bin/op")
            .arg("--ro-bind")
            .arg(h.join("transport"))
            .arg("/usr/bin/curl")
            .arg("--chdir")
            .arg(&ws)
            .arg("--")
            .arg(bin)
            .args(["action", "jira-read", "--issue", "DEMO-1"])
            .output()
            .unwrap()
    };

    // 1. Confirmed agy worker reads via .agents/service-actions/agy/jira-read/config.json.
    let first = run_read(&r1_bin);
    assert!(first.status.success(), "{first:?}");
    let r: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(r["result"], "JIRA_CONTEXT_PASS");

    // 2. Survives release switch via verified pinned binary re-exec.
    let switched = run_read(&r2_bin);
    assert!(switched.status.success(), "{switched:?}");
    let r: Value = serde_json::from_slice(&switched.stdout).unwrap();
    assert_eq!(r["result"], "JIRA_CONTEXT_PASS");

    // 3. Wrong tool in identity record (claude) cannot use the agy config path.
    write_identity("claude");
    let wrong_tool = run_read(&r1_bin);
    assert!(!wrong_tool.status.success());
    assert!(
        String::from_utf8_lossy(&wrong_tool.stderr)
            .contains("CONFIG_INVALID: session state does not match worker identity"),
        "{wrong_tool:?}"
    );
    write_identity("agy");

    // 4. Writable mode (0600) is refused.
    fs::set_permissions(&action_path, fs::Permissions::from_mode(0o600)).unwrap();
    let bad_mode = run_read(&r1_bin);
    assert!(!bad_mode.status.success());
    assert!(
        String::from_utf8_lossy(&bad_mode.stderr).contains("config.json has unsafe permissions"),
        "{bad_mode:?}"
    );

    // 5. Tampered content with restored 0400 mode is refused by digest check.
    let mut tampered = profile_bytes.clone();
    tampered.push(b' ');
    fs::write(&action_path, &tampered).unwrap();
    fs::set_permissions(&action_path, fs::Permissions::from_mode(0o400)).unwrap();
    let bad_digest = run_read(&r1_bin);
    assert!(!bad_digest.status.success());
    assert!(
        String::from_utf8_lossy(&bad_digest.stderr).contains("digest mismatch"),
        "{bad_digest:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn asc_feedback_saves_screenshots() {
    let s = setup("claude");
    install(&s, &[]);
    let h = s.home();
    let key = Command::new("/usr/bin/openssl")
        .args([
            "genpkey",
            "-algorithm",
            "EC",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
        ])
        .output()
        .unwrap();
    assert!(key.status.success(), "{key:?}");
    put(h, "key.pem", &key.stdout);
    program(
        h,
        "provider",
        format!(
            r#"#!/bin/sh
set -eu
case "$1" in
user) echo '{{"type":"SERVICE_ACCOUNT","state":"ACTIVE","id":"aaaaaaaaaaaaaaaaaaaaaaaaaa"}}';;
vault) echo '[{{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbb","name":"Example"}}]';;
run) shift 2
export ASC_KEY="$(cat {}/key.pem)" ASC_KEY_ID=ABCDE12345 ASC_ISSUER=57246542-96fe-1a63-e053-0824d011072a
exec "$@";;
*) exit 7;;
esac
"#,
            h.display()
        )
        .as_bytes(),
    );
    // Limit 1 has one good image, limit 2 only a foreign one, limit 3 breaks after a good one.
    program(
        h,
        "transport",
        br#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'curl OpenSSL/3 https'; exit 0; fi
config=$(cat <&2)
case "$*" in *tf-feedback*|*private*) exit 9;; esac
for url do :; done
good='{"url":"https://tf-feedback.itunes.apple.com/a?token=private","width":1,"height":2}'
foreign='{"url":"https://elsewhere.invalid/a","width":1,"height":2}'
links='"relationships":{"build":{"data":{"type":"builds","id":"b1"}},"tester":{"data":{"type":"betaTesters","id":"t1"}}}'
included='"included":[{"type":"builds","id":"b1","attributes":{"version":"42"}},{"type":"betaTesters","id":"t1","attributes":{"firstName":"Test"}}]'
# Like Apple, name the build and tester only when asked.
case "$url" in *include=build,tester*) ;; *) links='"relationships":{}' included='"links":{}';; esac
case "$url" in
https://api.appstoreconnect.apple.com/v1/apps/1) echo -n '{"data":{"id":"1"}}200';;
*/betaFeedbackScreenshotSubmissions*limit=1) echo -n "{\"data\":[{\"id\":\"f1\",\"attributes\":{\"screenshots\":[$foreign,$good]},$links}],$included}200";;
*/betaFeedbackScreenshotSubmissions*limit=2) echo -n "{\"data\":[{\"id\":\"f1\",\"attributes\":{\"screenshots\":[$foreign]}}]}200";;
*/betaFeedbackScreenshotSubmissions*limit=3) echo -n "{\"data\":[{\"id\":\"f1\",\"attributes\":{\"screenshots\":[$good]}},{\"id\":\"f2\",\"attributes\":{\"screenshots\":7}}]}200";;
*)
test "$config" = 'url = "https://tf-feedback.itunes.apple.com/a?token=private"' || exit 8
case "$*" in *--http1.1*) ;; *) exit 8;; esac
printf '\211PNG\r\n\032\npixels200';;
esac
"#,
    );
    let results = h.join("results");
    fs::create_dir(&results).unwrap();
    let read = |limit: &str| {
        s.command("/usr/bin/bwrap")
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .args(["--unshare-all", "--die-with-parent", "--new-session"])
            .args(["--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin"])
            .args([
                "--symlink",
                "usr/lib",
                "/lib",
                "--symlink",
                "usr/lib64",
                "/lib64",
            ])
            .args(["--tmpfs", "/usr/bin"])
            .args(["sh", "env", "cat", "openssl"].iter().flat_map(|name| {
                let path = format!("/usr/bin/{name}");
                ["--ro-bind".to_owned(), path.clone(), path]
            }))
            .args(["--proc", "/proc", "--dev", "/dev", "--bind"])
            .arg(&results)
            .args(["/tmp", "--ro-bind"])
            .args([h, h])
            .arg("--ro-bind")
            .arg(h.join("provider"))
            .args(["/usr/bin/op", "--ro-bind"])
            .arg(h.join("transport"))
            .args(["/usr/bin/curl", "--ro-bind"])
            .arg(binary::slop(&s))
            .args(["/slop", "--chdir"])
            .arg(h.join(BOT))
            .args([
                "--",
                "/slop",
                "action",
                "asc-read",
                "--feedback",
                "--limit",
                limit,
            ])
            .output()
            .unwrap()
    };
    let outside = |path: &Value| {
        let path = path.as_str().unwrap().strip_prefix("/tmp/").unwrap();
        results.join(path)
    };
    let result = |out: std::process::Output| {
        assert!(out.status.success(), "{out:?}");
        let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(receipt["result"], "ASC_READ_PASS");
        let file = outside(&receipt["result_file"]);
        let text = fs::read_to_string(&file).unwrap();
        let folder = file.parent().unwrap().join("screenshots");
        (serde_json::from_str::<Value>(&text).unwrap(), folder)
    };

    let (data, folder) = result(read("1"));
    let item = &data["data"]["data"][0];
    assert_eq!(item["related"]["build"]["version"], "42");
    assert_eq!(item["related"]["tester"]["firstName"], "Test");
    let shots = &item["attributes"]["screenshots"];
    assert_eq!(shots[0]["reason"], "HOST_NOT_ALLOWED");
    assert_eq!(shots[1]["saved"], true, "{shots}");
    assert!(!data.to_string().contains("token=private"));
    let image = outside(&shots[1]["path"]);
    assert_eq!(image.parent().unwrap(), folder);
    assert_eq!(fs::read(&image).unwrap(), b"\x89PNG\r\n\x1a\npixels");
    let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&folder), mode(&image)), (0o700, 0o600));

    let (_, folder) = result(read("2"));
    assert!(!folder.exists());

    let entries = || results.read_dir().unwrap().count();
    let before = entries();
    let failed = read("3");
    assert!(!failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("RESPONSE_INVALID"),
        "{failed:?}"
    );
    assert_eq!(entries(), before);
}

#[test]
fn provider_supervisor_checks_socket_and_caller() {
    use std::{
        os::{fd::OwnedFd, unix::net::UnixStream},
        process::Stdio,
    };

    let s = setup("claude");
    install(&s, &[]);
    let bin = binary::slop(&s);

    // Non-socket stdin fails the peer socket check in native::supervisor (both Linux and macOS).
    let pipe = s
        .command(&bin)
        .current_dir(s.home().join(BOT))
        .args(["action", "--provider"])
        .stdin(Stdio::piped())
        .output()
        .unwrap();
    assert!(!pipe.status.success(), "{pipe:?}");
    let out: Value = serde_json::from_slice(&pipe.stdout).unwrap();
    assert_eq!(
        out["error"],
        "ACTION_FAILED: supervisor peer socket check failed: not a socket"
    );

    // Connected UnixStream exercises os::peer() and os::process(peer), then rejects non-slop caller.
    let (_peer, input) = UnixStream::pair().unwrap();
    let sock = s
        .command(&bin)
        .current_dir(s.home().join(BOT))
        .args(["action", "--provider"])
        .stdin(Stdio::from(OwnedFd::from(input)))
        .output()
        .unwrap();
    assert!(!sock.status.success(), "{sock:?}");
    let out: Value = serde_json::from_slice(&sock.stdout).unwrap();
    assert_eq!(out["error"], "ACTION_FAILED: supervisor binary mismatch");

    // Closing the peer end before the child runs yields peer disconnected on macOS (ENOTCONN).
    let (peer, input) = UnixStream::pair().unwrap();
    drop(peer);
    let closed = s
        .command(&bin)
        .current_dir(s.home().join(BOT))
        .args(["action", "--provider"])
        .stdin(Stdio::from(OwnedFd::from(input)))
        .output()
        .unwrap();
    assert!(!closed.status.success(), "{closed:?}");
    let out: Value = serde_json::from_slice(&closed.stdout).unwrap();
    let expected_closed = if cfg!(target_os = "macos") {
        "ACTION_FAILED: supervisor peer socket check failed: peer disconnected"
    } else {
        "ACTION_FAILED: supervisor binary mismatch"
    };
    assert_eq!(out["error"], expected_closed);

    // Leaked service token in provider environment is refused without echoing the token.
    let leaked = s
        .command(&bin)
        .current_dir(s.home().join(BOT))
        .env("OP_SERVICE_ACCOUNT_TOKEN", "ops_secret_leak")
        .args(["action", "--provider"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!leaked.status.success(), "{leaked:?}");
    let text = String::from_utf8_lossy(&leaked.stdout);
    let out: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        out["error"],
        "CONFIG_INVALID: service token leaked into provider"
    );
    assert!(!text.contains("ops_secret_leak"));
}
