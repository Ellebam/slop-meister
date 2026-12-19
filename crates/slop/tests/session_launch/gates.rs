use super::*;

#[test]
fn gate_and_proof_delivery() {
    delivery(true);
}
#[test]
fn gate_and_proof_delivery_with_optional_tester() {
    delivery(false);
}

fn freeze(t: &World, ws: &Path, value: &str) -> String {
    put(ws.join("change"), value);
    t.git(ws, &["add", "change"]);
    t.git(ws, &["commit", "-qm", "Apply change"]);
    t.ok(ws, &["candidate", "freeze"])["id"]
        .as_str()
        .unwrap()
        .into()
}

fn delivery(high: bool) {
    let name = "slopmeister-replay";
    let mut t = World::new(name);
    t.kickoff = "Mode: spine\n\nCheck it.";
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_GROUP", "1".into());
    let home = &t.home;
    let ws = &t.ws;
    let repo = &t.repo;
    let config = home.join(".config/slop");
    put(
        config.join("overlay/plots/custom/plot.toml"),
        PLOT.replace("commit = \"allow\"", "commit = \"deny\""),
    );
    for file in Path::new(ROOT)
        .join("assets/plots/slopmeister")
        .read_dir()
        .unwrap()
    {
        let file = file.unwrap();
        if file.file_name() != "plot.toml" {
            put(
                config.join("overlay/plots/custom").join(file.file_name()),
                text(file.path()),
            );
        }
    }
    t.error(
        home,
        &[
            "launch",
            path(repo),
            "custom",
            "custom-worker",
            "--tool",
            "codex",
            "--preflight",
        ],
        "[plot.custom.gate]",
    );
    let launch = [
        "launch",
        path(repo),
        "slopmeister",
        name,
        "--tool",
        "codex",
        "--model",
        "fixture-model",
        "--confirm-timeout",
        "3",
    ];
    for extra in [&["--preflight"][..], &[]] {
        let reply = t.error(
            home,
            &[&launch[..], &["--set", "stability=high"], extra].concat(),
            "[plot.slopmeister.mutation]",
        );
        let msg = reply["error"].as_str().unwrap();
        assert!(
            msg.contains("spine.toml")
                && msg.contains("timeout_s")
                && msg.contains("command")
                && !ws.exists()
        );
    }
    assert_eq!(
        t.ok(home, &[&launch[..], &["--preflight"]].concat())["gate"],
        "standard"
    );
    assert_eq!(
        t.ok(
            home,
            &[
                "launch",
                path(repo),
                "example-notes",
                "example-notes-read",
                "--tool",
                "codex",
                "--set",
                "stability=high",
                "--preflight"
            ]
        )["preflight"],
        true
    );
    let second = t.target("second");
    t.origin(repo);
    t.origin(&second);
    let (hook, stability) = if high {
        ("mutation", "stability=high")
    } else {
        ("gate", "stability=normal")
    };
    let support = if high { "codex" } else { "claude" };
    put(
        config.join("spine.toml"),
        format!(
            "[profile.default.support]\ntool='{support}'\n[plot.slopmeister.{hook}]\ncommand=[\"test\",\"-s\",\"change\"]\ntimeout_s=10\n"
        ),
    );
    t.ok(
        home,
        &[
            &launch[..],
            &["--set", stability, "--repository", path(&second)],
        ]
        .concat(),
    );
    let companion = ws.join(".slopmeister-repos/second");
    freeze(&t, ws, "");
    let gate = ["spine", "gate"];
    let failure = t.error(ws, &gate, "failed gate record");
    let message = failure["error"].as_str().unwrap();
    assert!(message.contains("exit 1") && message.contains("slop spine explain"));
    let first = freeze(&t, ws, "one");
    let mut other = freeze(&t, &companion, if high { "broken" } else { "two" });
    assert_eq!(
        t.ok(ws, &["spine", "gate", "--cwd", path(ws)])["depth"],
        if high { "mutation" } else { "standard" }
    );
    let child = repo.join(".worktrees/slopmeister-proof");
    fs::remove_file(t.state.join("live")).unwrap();
    t.env.insert("TEST_OWNER", path(ws).into());
    t.env.insert("TEST_WS", path(&child).into());
    let proof = t.ok(
        home,
        &[
            "launch",
            path(repo),
            "slopmeister",
            "slopmeister-proof",
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--proof-for",
            name,
            "--confirm-timeout",
            "3",
        ],
    );
    assert_eq!(proof["proof_run"], "run_proof");
    let evidence = t.root.join("evidence");
    put(&evidence, "Checked the frozen change");
    let receipt = |t: &World, candidate: &str, verdict: &str, kind: &str, error: &str| {
        let args = [
            "spine",
            "receipt",
            kind,
            "--candidate",
            candidate,
            "--verdict",
            verdict,
            "--evidence-file",
            path(&evidence),
        ];
        if error.is_empty() {
            t.ok(&child, &args)
        } else {
            t.error(&child, &args, error)
        }
    };
    let pickup = ["spine", "receipt", "tester", "--run", "run_proof"];
    let recheck = ["spine", "receipt", "recheck", "--run", "run_proof"];
    t.env.insert("ORCA_TERMINAL_HANDLE", "term_fixture".into());
    receipt(&t, &first, "pass", "tester", "proof terminal");
    t.env.insert("ORCA_TERMINAL_HANDLE", "term_proof".into());
    let send = |id: &str, verdict: &str, kind: &str| receipt(&t, id, verdict, kind, "");
    let file = t.state.join("slopmeister-proof.run");
    let run = text(&file);
    put(&file, "run_abcdef12");
    receipt(&t, &first, "pass", "tester", "unconfirmed-run");
    put(file, run);
    assert_eq!(
        t.ok(ws, &["spine", "explain"])["proof_runs"],
        json!(["run_proof"])
    );
    receipt(&t, &"0".repeat(64), "pass", "tester", "candidate");
    receipt(&t, &first, "pass", "gate", "tester or recheck");
    fs::set_permissions(&evidence, fs::Permissions::from_mode(0o644)).unwrap();
    receipt(&t, &first, "pass", "tester", "private evidence");
    fs::set_permissions(&evidence, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        send(&first, "pass", "tester")["next"],
        "slop spine receipt tester --run run_proof"
    );
    t.error(
        ws,
        &["spine", "receipt", "tester", "--run", "run_abcdef12"],
        "foreign proof",
    );
    t.error(ws, &recheck, "proof-run_proof-recheck.json");
    assert_eq!(t.ok(ws, &pickup)["candidate"], first);
    send(&first, "fail", "tester");
    t.error(ws, &pickup, "failed tester");
    send(&first, "pass", "tester");
    t.ok(ws, &pickup);
    send(&other, "fail", "tester");
    t.error(&companion, &pickup, "failed tester");
    if high {
        other = freeze(&t, &companion, "two");
        send(&other, "pass", "tester");
        assert_eq!(t.ok(&companion, &pickup)["candidate"], other);
    }
    put(home.join("original"), path(ws));
    executable(
        t.home.join(".local/bin").join(support),
        r#"#!/bin/sh
set -eu
case "$0" in
    */claude)
        case " $* " in *" --tools Bash,Read,Grep,Glob "*) ;; *) exit 1 ;; esac
        ;;
esac
while test "$1" != --add-dir; do shift; done
grep -Fq "$2"
grep -Eq '^(two|changed)$' "$2/change"
grep -Eq '^(one|fixed)$' change
test ! -e "$2/AGENTS.md"
if test -f "$HOME/controls"; then
    git -C "$2" config core.fsmonitor false
elif test -f "$HOME/mutate"; then
    echo modified >> "$2/change"
else
    echo combined >> "$HOME/reviews"
fi
if test "${0##*/}" = claude; then
    test "$PWD" != "$(cat "$HOME/original")"
    test "$2" != "$(cat "$HOME/original")/.slopmeister-repos/second"
    test "$(ls -ld "$2" | cut -c1-10)" = drwx------
    bash -c 'test -f change && test -f "$1/change"' sh "$2"
    echo '{"type":"control_response","response":{"request_id":"settings","subtype":"success","response":{"applied":{"model":"claude-opus-5-5","effort":"high"}}}}'
    echo '{"type":"result","subtype":"success","is_error":false,"modelUsage":{"claude-opus-5-5":{"outputTokens":42}},"structured_output":{"passed":true}}'
    exit 0
fi
printf 'OpenAI Codex v0.177.1\n--------\nworkdir: .\nmodel: gpt-6.2-sol\nreasoning effort: high\n--------\n' >&2
echo '{"passed":true}'
"#,
    );
    let review = [
        "review",
        "run",
        "--mode",
        "diff",
        "--guide",
        path(&evidence),
        "--prompt",
        "Check both trees",
    ];
    put(home.join("mutate"), "companion");
    t.error(ws, &review, "review subject changed");
    assert_eq!(text(companion.join("change")), "two");
    fs::remove_file(home.join("mutate")).unwrap();
    if !high {
        put(companion.join("change"), "changed after freeze");
        t.error(
            ws,
            &review,
            "second: snapshot without system or global Git settings",
        );
        put(companion.join("change"), "two");
        put(home.join("controls"), "companion");
        t.error(ws, &review, "review subject changed");
        fs::remove_file(home.join("controls")).unwrap();
    }
    let verdict = t.ok(ws, &[&review[..], &["--candidate", &first]].concat());
    assert_eq!(verdict["tool"], support);
    assert_eq!(verdict["members"][0]["candidate"], first);
    assert_eq!(verdict["members"][1]["candidate"], other);
    assert_eq!(t.ok(ws, &review), verdict);
    assert_eq!(text(home.join("reviews")), "combined\n");
    let status = ["review", "replace", "--mode", "diff", "--status"];
    assert_eq!(t.ok(ws, &status)["current"], true);
    t.error(&companion, &review, "primary");
    let check = ["deliver", "--check"];
    let push = ["deliver", "--push-only"];
    t.error(ws, &["deliver", "--check", "--push-only"], "--check");
    assert!(
        t.error(ws, &push, "gate.json")["error"]
            .as_str()
            .unwrap()
            .contains("second")
    );
    t.ok(&companion, &gate);
    if !high {
        t.error(ws, &check, "failed tester");
        t.error(&companion, &push, "failed tester");
        t.git(
            &companion,
            &["commit", "--allow-empty", "-qm", "Keep frozen tree"],
        );
        assert_eq!(t.ok(ws, &review), verdict);
        put(companion.join("change"), "changed after commit");
        t.error(
            ws,
            &review,
            "second: commit does not match frozen candidate",
        );
        return;
    }
    t.error(ws, &check, "recheck");
    send(&other, "pass", "recheck");
    t.ok(&companion, &recheck);
    send(&first, "fail", "tester");
    t.error(&companion, &check, "proof changed");
    send(&first, "pass", "tester");
    t.ok(ws, &pickup);
    put(companion.join("change"), "drift");
    t.error(ws, &push, "changed");
    put(companion.join("change"), "two");
    let remote = t.git(&companion, &["remote", "get-url", "origin"]);
    t.git(
        &companion,
        &["remote", "set-url", "origin", path(&t.root.join("wrong"))],
    );
    t.error(ws, &push, "origin differs");
    t.git(&companion, &["remote", "set-url", "origin", &remote]);
    for member in [ws, &companion] {
        assert_eq!(t.ok(member, &check)["ready"], true);
        assert!(
            t.git(
                member,
                &["ls-remote", "origin", &format!("refs/heads/{name}")]
            )
            .is_empty()
        );
        assert_eq!(t.ok(member, &push)["pushed"], true);
    }
    other = freeze(&t, &companion, "changed");
    assert_eq!(t.ok(ws, &status)["current"], false);
    t.error(ws, &review, "members changed");
    t.error(ws, &push, "members changed");
    t.ok(&companion, &gate);
    send(&other, "pass", "tester");
    t.ok(&companion, &pickup);
    send(&other, "pass", "recheck");
    t.ok(&companion, &recheck);
    let fixed = freeze(&t, ws, "fixed");
    t.ok(ws, &gate);
    receipt(&t, &first, "pass", "tester", "candidate");
    t.ok(ws, &status[..4]);
    t.ok(ws, &review);
    send(&fixed, "pass", "tester");
    t.ok(ws, &pickup);
    t.error(&companion, &check, "recheck");
    send(&fixed, "pass", "recheck");
    t.ok(ws, &recheck);
    assert_eq!(t.ok(&companion, &check)["ready"], true);
    let third = t.target("third");
    t.origin(&third);
    t.ok(
        ws,
        &[
            "workspace",
            "repository",
            "add",
            "--workspace",
            path(ws),
            "--repo",
            path(&third),
        ],
    );
    freeze(&t, &ws.join(".slopmeister-repos/third"), "three");
    assert_eq!(t.ok(ws, &status)["current"], false);
    t.error(ws, &review, "members changed");
    t.error(&companion, &push, "members changed");
}
