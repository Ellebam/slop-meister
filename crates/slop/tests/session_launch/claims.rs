use super::*;
use std::os::unix::fs::MetadataExt;

const GH: &str = r#"#!/bin/sh
set -eu
if test "$1 $2" = "issue view"; then printf 'Mode: freeform\n\nFrom the issue.\n'; exit 0; fi
test "$1 $2 $3 $4" = "api --hostname github.com -X"
cd "$PLOT_SESSION_STATE_DIR"
labels='[{"name":"agent:claimed"}]'
case "$5 $6" in
'GET repos/example/demo/issues/17')
    state=open
    if test -f closed; then state=closed; fi
    if ! test -f claimed; then labels='[]'; fi
    printf '{"number":17,"state":"%s","labels":%s}\n' "$state" "$labels" ;;
'GET repos/example/demo/labels?per_page=100&page=1') echo "$labels" ;;
'DELETE repos/example/demo/issues/17/labels/agent%3Aclaimed')
    test ! -f live
    rm claimed
    echo '[]' ;;
'POST repos/example/demo/issues/17/labels')
    test "$7 $8" = "-f labels[]=agent:claimed"
    test -f live
    echo claimed >> claimed
    echo "$labels" ;;
*) exit 12 ;;
esac
"#;

#[test]
fn managed_claim_and_release_follow_confirmed_delivery() {
    let mut t = World::new("slopmeister-managed");
    let (bot, _guard) = manager(&mut t);
    for (name, script) in [
        ("gh", GH),
        (
            "ssh",
            "#!/bin/sh\nexport HOME=\"$TEST_REMOTE_HOME\"\nexec \"$TEST_SLOP\" remote-stdio\n",
        ),
    ] {
        let file = t.tools.join(name);
        fs::remove_file(&file).unwrap();
        executable(file, script);
    }
    t.git(
        &t.repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/demo.git",
        ],
    );
    for (entry, content) in [
        (".claude/commands/x.md", "COMMITTED_77"),
        (".claude/settings.local.json", "{}"),
        (".codex/config.toml", "CODEX_MARKER_77"),
        ("nested/.agents/settings", "NESTED_MARKER_77"),
        (".mcp.json", "{}"),
        ("AGENTS.md", "upstream"),
    ] {
        put(t.repo.join(entry), content);
    }
    t.git(&t.repo, &["add", "."]);
    t.git(&t.repo, &["commit", "-qm", "Config"]);
    let checkout = t.home.join(".slopmeister/checkout");
    private_dir(checkout.parent().unwrap());
    private_dir(&t.root.join("installed/tmp"));
    symlink(t.root.join("installed"), &checkout).unwrap();
    t.state = checkout.join("tmp/plot-session");
    fs::rename(t.root.join("state"), &t.state).unwrap();
    t.env
        .insert("PLOT_SESSION_STATE_DIR", path(&t.state).into());
    for (name, close) in [
        ("slopmeister-managed", false),
        ("slopmeister-complete", true),
    ] {
        t.ws = t.repo.join(".worktrees").join(name);
        t.env.insert("TEST_WS", path(&t.ws).into());
        let managed = [
            "launch",
            path(&t.repo),
            "slopmeister",
            name,
            "--issue-id",
            "17",
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--managed-by",
            "bot:sample",
            "--confirm-timeout",
            "3",
        ];
        assert_eq!(t.ok(&bot, &managed)["confirmed"], true);
        t.ok(&bot, &["workspace", "check", "--verify-only", path(&t.ws)]);
        let receipt = read(t.config(&t.ws).join("issue.json"));
        assert_eq!(receipt["phase"], "claimed");
        assert_eq!(receipt["issue"], 17);
        assert_eq!(
            receipt["kickoff"],
            json!(t.state.join(format!("{name}.md")).canonicalize().unwrap())
        );
        t.error(&bot, &managed, "workspace exists");
        // The preflight answer must refuse what the restart itself would refuse.
        let preflight = |issue| {
            let mut args = managed.to_vec();
            args[5] = issue;
            args.extend(["--redispatch", "--preflight"]);
            t.reply(&bot, &args)
        };
        assert_eq!(preflight("17")["ok"], true);
        let other = preflight("18");
        assert!(
            other["ok"] == false
                && other["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("issue association")),
            "{other}"
        );
        let head = t.git(&t.ws, &["rev-parse", "HEAD"]);
        if !close {
            clearance(&mut t, &bot, &head);
            let calls = text(t.state.join("calls"));
            assert_eq!(
                calls.lines().filter(|s| *s == "orchestration send").count(),
                1
            );
            assert_eq!(calls.lines().filter(|s| *s == "terminal create").count(), 1);
            assert_eq!(text(t.state.join("claimed")), "claimed\n");
            let roster = read(bot.join(".slopmeister-tmp/worker-watch/roster.json"));
            assert_eq!(
                roster["workers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|v| v["workspace"] == json!(t.ws))
                    .count(),
                1
            );
        }
        cleanup(&t, &bot, name, &head, close);
    }
}

fn github_world(name: &str) -> World {
    let mut t = World::new(name);
    let gh = t.tools.join("gh");
    fs::remove_file(&gh).unwrap();
    executable(gh, GH);
    let origin = "https://github.com/example/demo.git";
    t.git(&t.repo, &["remote", "add", "origin", origin]);
    private_dir(&t.home.join(".slopmeister/checkout"));
    private_dir(&t.state);
    t.kickoff = "Mode: freeform\n\nOrders from the caller.";
    t
}

fn with_stdin(t: &World, args: &[&str], stdin: Stdio) -> Value {
    let mut child = t
        .cmd(&t.home, "sh")
        // The closed case needs a shell, because a child otherwise always has an input.
        .args(["-c", r#"[ "$1" = closed ] && exec <&-; shift; exec "$@""#])
        .args(["sh", args[0], SLOP, "--json"])
        .args(&args[1..])
        .stdin(stdin)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Keep a piped input open and silent until the launch ends.
    let input = child.stdin.take();
    let out = child.wait_with_output().unwrap();
    drop(input);
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn issue_launch_refuses_text_on_stdin_and_never_waits_for_it() {
    for kind in ["empty", "closed", "silent"] {
        let name = format!("slopmeister-input-{kind}");
        let t = github_world(&name);
        let args = [
            "launch",
            path(&t.repo),
            "slopmeister",
            &name,
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--confirm-timeout",
            "3",
            "--issue",
            "17",
        ];
        if kind == "empty" {
            for extra in [&[][..], &["--preflight"]] {
                t.refuses_text(&[&args, extra].concat(), "--issue-id 17");
            }
            assert!(!t.ws.exists());
            assert!(t.git(&t.repo, &["branch", "--list", &name]).is_empty());
            assert!(!t.state.join("claimed").exists());
        }
        let stdin = if kind == "silent" {
            Stdio::piped()
        } else {
            Stdio::null()
        };
        let reply = with_stdin(&t, &[&[kind][..], &args].concat(), stdin);
        assert_eq!(reply["result"]["confirmed"], true, "{kind}: {reply}");
        let kickoff = text(t.state.join(format!("{name}.md")));
        assert!(kickoff.contains("From the issue."), "{kind}: {kickoff}");
        assert_eq!(read(t.config(&t.ws).join("issue.json"))["phase"], "claimed");
    }
}

#[test]
fn printed_retry_keeps_the_issue_when_no_issue_file_was_written() {
    for flag in ["--issue", "--issue-id"] {
        let name = format!("slopmeister-retry{}", &flag[1..]);
        let mut t = github_world(&name);
        t.env.insert("TEST_ORCA_ADD_FAIL", "1".into());
        let args = [
            "launch",
            path(&t.repo),
            "slopmeister",
            &name,
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--confirm-timeout",
            "3",
            flag,
            "17",
        ];
        let failed = t.reply(&t.home, &args);
        let msg = failed["error"].as_str().unwrap();
        assert!(!t.config(&t.ws).join("issue.json").exists(), "{msg}");
        let retry = msg.split_once("retry: ikarus ").unwrap().1;
        assert!(retry.contains(&format!("{flag} 17")), "{msg}");
        let retry = retry.trim_end_matches(" < <kickoff-file>");
        t.env.remove("TEST_ORCA_ADD_FAIL");
        let args: Vec<_> = retry.split_whitespace().collect();
        assert_eq!(t.ok(&t.home, &args)["confirmed"], true);
        let saved = read(t.config(&t.ws).join("issue.json"));
        assert_eq!(
            (&saved["issue"], &saved["phase"]),
            (&json!(17), &json!("claimed"))
        );
        let wanted = if flag == "--issue" {
            "From the issue."
        } else {
            "Orders from the caller."
        };
        assert!(text(t.state.join(format!("{name}.md"))).contains(wanted));

        let recover = ["launch", path(&t.repo), "slopmeister", &name];
        t.refuses_text(
            &[&recover[..], &["--confirm", "--issue", "17"]].concat(),
            "--issue-id 17",
        );
        // A worker that started had its issue saved, so a missing file is a lost one.
        fs::remove_file(t.config(&t.ws).join("issue.json")).unwrap();
        t.error(
            &t.home,
            &[&recover[..], &["--redispatch", "--issue-id", "18"]].concat(),
            "missing or unreadable issue association",
        );
    }
}

#[test]
fn repin_preserves_issue_claim_across_tool_switch() {
    let name = "slopmeister-claim-repin";
    let mut t = World::new(name);
    private_dir(&t.root.join("claude/projects"));
    let (bot, _guard) = manager(&mut t);
    let gh = t.tools.join("gh");
    fs::remove_file(&gh).unwrap();
    executable(gh, GH);
    t.git(
        &t.repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/demo.git",
        ],
    );
    let checkout = t.home.join(".slopmeister/checkout");
    private_dir(checkout.parent().unwrap());
    private_dir(&t.root.join("installed/tmp"));
    symlink(t.root.join("installed"), &checkout).unwrap();
    t.state = checkout.join("tmp/plot-session");
    fs::rename(t.root.join("state"), &t.state).unwrap();
    t.env
        .insert("PLOT_SESSION_STATE_DIR", path(&t.state).into());
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());

    let first = t.ok(
        &bot,
        &[
            "launch",
            path(&t.repo),
            "slopmeister",
            name,
            "--issue-id",
            "17",
            "--tool",
            "codex",
            "--model",
            "gpt-6.2-sol",
            "--managed-by",
            "bot:sample",
            "--confirm-timeout",
            "3",
        ],
    );
    assert_eq!(first["confirmed"], true);
    let note = t.ws.join(format!("{name}-NOTES.md"));
    put(&note, "keep claimed notes\n");
    let head = t.git(&t.ws, &["rev-parse", "HEAD"]);

    t.env.insert("TEST_TOOL", "claude".into());
    t.env.insert("TEST_MODEL", "claude-opus-5-6".into());
    let repinned = t.ok(
        &bot,
        &[
            "launch",
            path(&t.repo),
            "slopmeister",
            name,
            "--redispatch",
            "--repin",
            "--tool",
            "claude",
            "--model",
            "claude-opus-5-6",
            "--managed-by",
            "bot:sample",
            "--confirm-timeout",
            "3",
        ],
    );
    assert_eq!(repinned["confirmed"], true);
    assert_eq!(repinned["tool"], "claude");
    assert_eq!(t.git(&t.ws, &["branch", "--show-current"]), name);
    assert_eq!(t.git(&t.ws, &["rev-parse", "HEAD"]), head);
    assert_eq!(text(&note), "keep claimed notes\n");

    let inspected = t.ok(&bot, &["claims", "inspect", "--workspace", path(&t.ws)]);
    assert_eq!(inspected["receipt"]["phase"], "claimed");
    assert_eq!(inspected["receipt"]["issue"], 17);
    assert_eq!(inspected["receipt"]["delivery"]["tool"], "claude");
    assert_eq!(
        inspected["receipt"]["previous_deliveries"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        inspected["receipt"]["previous_deliveries"][0]["delivery"]["tool"],
        "codex"
    );
}

fn cleanup(t: &World, bot: &Path, name: &str, head: &str, closed: bool) {
    let ws = &t.ws;
    let state = t.home.join(".local/state/slop");
    let key = sha256(path(ws));
    let meta = ws.metadata().unwrap();
    let pin = state.join(format!(
        "launch-refs/{key}.{}.{}.json",
        meta.dev(),
        meta.ino()
    ));
    let identity = state.join(format!("launch/{key}.json"));
    assert!(identity.exists() && pin.exists());
    let claim = |action: &str| t.reply(bot, &["claims", action, "--workspace", path(ws)]);
    let remove = ["workspace", "remove", path(ws)];
    let current = claim("inspect");
    assert_eq!(
        current["result"]["receipt"]["phase"], "claimed",
        "{current}"
    );
    assert!(
        !current["result"]["processes"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(current["result"]["issue"]["state"], "open");
    assert_eq!(
        claim("release")["error"],
        "release requires a stopped worker"
    );
    fs::remove_file(t.state.join("live")).unwrap();
    t.error(bot, &remove, "active or uncertain issue claim");
    if closed {
        put(t.state.join("closed"), "");
        assert_eq!(
            claim("release")["error"],
            "release requires an open issue and stopped worker"
        );
    }
    assert!(t.state.join("claimed").exists());
    let phase = if closed { "closed" } else { "released" };
    let done = claim(if closed { "close" } else { "release" });
    assert_eq!(done["result"]["phase"], phase, "{done}");
    let after = claim("inspect");
    assert_eq!(after["result"]["receipt"]["phase"], phase);
    assert_eq!(after["result"]["processes"], json!([]));
    assert_eq!(
        after["result"]["issue"]["state"],
        if closed { "closed" } else { "open" }
    );
    assert_eq!(after["result"]["issue"]["labels"], json!([]));
    assert!(!t.state.join("claimed").exists());
    let scratch = ws.join("unsaved.txt");
    put(&scratch, "keep");
    t.error(bot, &remove, "workspace contains unsaved work");
    assert!(text(&scratch) == "keep" && pin.exists() && identity.exists());
    fs::remove_file(scratch).unwrap();
    t.ok(bot, &remove);
    assert!(!ws.exists() && !pin.exists() && !identity.exists());
    assert!(
        !t.git(&t.repo, &["worktree", "list", "--porcelain"])
            .contains(path(ws))
    );
    assert_eq!(
        t.git(&t.repo, &["rev-parse", &format!("refs/heads/{name}")]),
        head
    );
}

fn clearance(t: &mut World, bot: &Path, head: &str) {
    let sender = t.root.join("sender");
    for dir in [&t.home, &sender] {
        put(dir.join(".ssh/slopmeister-remote.conf"), "Host sample\n");
    }
    let cfg = t.home.join(".config/slop");
    put(cfg.join("host"), "sample");
    put(
        cfg.join("hosts.json"),
        r#"{"agent_hosts":{"hosts":{"sample":{}}}}"#,
    );
    put(
        cfg.join("config.toml"),
        "[features]\norca=true\ngithub=true\n",
    );
    t.env.insert("TEST_REMOTE_HOME", path(&t.home).into());
    t.env.insert("HOME", path(&sender).into());
    let ws = &t.ws;
    t.error(
        bot,
        &[
            "launch",
            path(&t.repo),
            "slopmeister",
            "slopmeister-second",
            "--issue-id",
            "17",
            "--tool",
            "claude",
            "--host",
            "sample",
        ],
        "already claimed",
    );
    assert!(!ws.parent().unwrap().join("slopmeister-second").exists());
    t.git(ws, &["update-ref", "refs/remotes/origin/main", head]);
    t.git(
        ws,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    let patterns = t.root.join("patterns");
    t.env
        .insert("SLOPMEISTER_PRIVATE_PATTERNS", path(&patterns).into());
    put(&patterns, "SYNTHETIC_99");
    let push = [
        "mail",
        "bot-clear-push",
        "--workspace",
        path(ws),
        "--host",
        "sample",
        "--to",
        "term_fixture",
        "--subject",
        "test",
        "--body",
        head,
        "--head",
        head,
        "--check-leak",
    ];
    let result = t.ok(bot, &push);
    assert_eq!(result["cleared"], true);
    assert_eq!(result["checks"]["leak_scan"], true);
    assert!(
        !ws.join(".claude/commands/x.md").exists() && !ws.join("nested/.agents/settings").exists()
    );
    assert!(!text(ws.join(".codex/config.toml")).contains("CODEX_MARKER_77"));
    let leak = ws.join("untracked");
    for marker in [
        "COMMITTED_77",
        "CODEX_MARKER_77",
        "NESTED_MARKER_77",
        "SYNTHETIC_99",
    ] {
        put(&patterns, marker);
        if marker == "SYNTHETIC_99" {
            put(&leak, b"\xffSYNTHETIC_99");
        }
        let blocked = t.reply(bot, &push);
        assert_eq!(blocked["result"]["checks"]["leak_scan"], false, "{blocked}");
        assert_eq!(blocked["result"]["sent"], false);
        assert!(!blocked.to_string().contains(marker));
        let why = blocked["result"]["error"].as_str().unwrap();
        assert!(
            why.contains("failed: private identifier or secret found"),
            "{why}"
        );
    }
    fs::remove_file(leak).unwrap();
    // A check that could not run is no leak, and each cause has its own text.
    let refused = |cause: &str| {
        let blocked = t.reply(bot, &push);
        let why = blocked["result"]["error"].as_str().unwrap();
        assert!(why.contains(cause), "{why}");
        assert_eq!(blocked["result"]["sent"], false);
    };
    fs::remove_file(&patterns).unwrap();
    refused("set SLOPMEISTER_PRIVATE_PATTERNS");
    put(&patterns, "SYNTHETIC_99");
    let head = "refs/remotes/origin/HEAD";
    let base = t.git(ws, &["symbolic-ref", head]);
    t.git(ws, &["symbolic-ref", "--delete", head]);
    refused("cannot verify origin/HEAD");
    t.git(ws, &["symbolic-ref", head, base.trim()]);
    let stale = t.reply(
        bot,
        &[&push[..11], &["deadbee", "--head", "deadbee"]].concat(),
    );
    assert_eq!(stale["result"]["sent"], false);
    assert!(
        stale["result"]["error"]
            .as_str()
            .unwrap()
            .contains("--head")
    );
    t.env.insert("HOME", path(&t.home).into());
    let local = ws.join(".claude/settings.local.json");
    assert!(!local.exists());
    put(&local, "SYNTHETIC_99");
    let scan = ["quality", "--inventory", "--root", path(ws)];
    let denied = t.reply(bot, &scan);
    assert_eq!(denied["ok"], false);
    assert!(
        denied.to_string().contains("private identifier")
            && !denied.to_string().contains("SYNTHETIC_99")
    );
    fs::remove_file(local).unwrap();
    let delivered = ws.join("AGENTS.md");
    let original = text(&delivered);
    fs::write(&delivered, original.clone() + "changed").unwrap();
    let drift = t.reply(bot, &scan);
    assert!(drift["ok"] == false && drift.to_string().contains("workspace check"));
    fs::write(delivered, original).unwrap();
    assert_eq!(t.reply(bot, &scan)["ok"], true);
}
