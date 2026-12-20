use super::*;
use serde_json::{Value, json};
use std::process::Command;

const BOT: &str = ".orca/bots/sample";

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
        "unverified",
    );
    install(&s, &["--rollback", &path]);
    assert!(!h.join(&path).exists());
    refused(cli(&s).arg("jira-read"), "unverified");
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
    put(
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
    put(
        h,
        "transport",
        br#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'curl OpenSSL/3 https'; exit 0; fi
cat <&2 >/dev/null
for url do :; done
case "$url" in
https://second.invalid/rest/api/2/myself) echo -n '{"name":"reader"}200';;
https://second.invalid/rest/api/2/issue/DEMO-1*) echo -n '{"key":"DEMO-1","fields":{}}200';;
https://demo.invalid/rest/api/user/current) echo -n '{"username":"reader","type":"known"}200';;
https://demo.invalid/rest/api/content/123*) echo -n '{"id":"123","version":{"number":1}}200';;
*) exit 8;;
esac
"#,
    );
    for file in ["provider", "transport"] {
        fs::set_permissions(h.join(file), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let results = h.join("results");
    fs::create_dir(&results).unwrap();
    for (args, expected) in [
        (
            &["jira-read", "--plot", "second", "--issue", "DEMO-1"][..],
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
        assert!(out.status.success(), "{out:?}");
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
    }
}
