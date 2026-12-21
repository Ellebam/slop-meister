use slop_testkit::api::Sandbox;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const SLOP: &str = env!("CARGO_BIN_EXE_slop");

#[test]
fn kickoff_accepts_standard_input() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let mut child = sandbox
        .command(SLOP)
        .args(["kickoff", "check", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Mode: freeform\n\nRead the example.\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    assert_eq!(
        output.stdout,
        b"kickoff adheres: stdin (33 bytes, 2 paragraphs)\n"
    );
}

#[test]
fn shipped_plots_are_a_read_only_fallback() {
    use std::{fs, os::unix::fs::symlink};
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let root = sandbox.home();
    fs::create_dir_all(root.join("assets/plots/sample")).unwrap();
    let mut list = sandbox.command(SLOP);
    list.args(["plots", "list"]);
    let rows = |cmd: &mut Command| {
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(rows(&mut list), "sample\ttemplate\t-\t-\n");
    let result = sandbox
        .command(SLOP)
        .args(["plots", "declare", "sample"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("expected a regular declaration directory"),
        "{result:?}"
    );
    assert!(!root.join("assets/plots/sample/plot.toml").exists());
    symlink("absent", root.join("plots")).unwrap();
    assert!(
        String::from_utf8_lossy(&list.output().unwrap().stderr)
            .contains("expected a regular declaration directory")
    );
    fs::remove_file(root.join("plots")).unwrap();
    fs::create_dir_all(root.join("plots/private")).unwrap();
    assert_eq!(rows(&mut list), "private\ttemplate\t-\t-\n");
    assert_eq!(
        rows(list.env("PLOT_DECLARATIONS", "assets/plots")),
        "sample\ttemplate\t-\t-\n"
    );
}

fn query(args: &[&str], code: i32) -> String {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let output = sandbox
        .command(SLOP)
        .env(
            "PLOT_DECLARATIONS",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/plots"),
        )
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{args:?} {output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn public_plot_queries_distinguish_templates_and_permissions() {
    let list = query(&["plots", "list"], 0);
    for name in ["code", "freeform", "inject", "vault"] {
        assert!(
            list.lines()
                .any(|row| row == format!("{name}\ttemplate\t-\t-"))
        );
    }
    for (name, tasks, access) in [
        ("example-app", "manual", "allow"),
        ("example-client", "manual", "deny"),
        ("example-notes", "vault", "deny"),
        ("slopmeister", "github", "allow"),
    ] {
        assert!(
            list.lines()
                .any(|row| row == format!("{name}\tinject\t{tasks}\t{access}"))
        );
        assert_eq!(query(&["plots", "show", name], 0), "inject\n");
        for (flag, expected) in [
            ("--tasks", tasks),
            ("--commit", access),
            ("--shipping", access),
        ] {
            assert_eq!(
                query(&["plots", "show", flag, name], 0),
                format!("{expected}\n")
            );
        }
        let slots = query(&["plots", "show", "--slots", name], 0);
        if name == "example-app" {
            assert!(slots.contains("port\tPG_PORT\t5432\n"));
            assert!(slots.ends_with("compose\t-\tdocker/docker-compose.slot.yml\nslots\tmax\t6\n"));
        } else {
            assert_eq!(slots, "none\t-\t-\n");
        }
    }
}

#[test]
fn kickoff_files_report_rules_at_the_offending_lines() {
    let rules = query(&["kickoff", "rules"], 0);
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    for mode in ["spine", "freeform"] {
        let path = sandbox.home().join("task.md");
        let text = format!("Mode: {mode}\n\nCheck it.");
        std::fs::write(&path, &text).unwrap();
        let args = ["kickoff", "check", path.to_str().unwrap()];
        assert_eq!(
            query(&args, 0),
            format!(
                "kickoff adheres: {} ({} bytes, 2 paragraphs)\n",
                path.display(),
                text.len()
            )
        );
        let repeated = "Read AGENTS.md first. Create FIXTURE-NOTES.md. Run the whole ten-step spine.\n\nOne decision per message. Both external review gates apply. Close out at every pause.";
        std::fs::write(&path, format!("{text}\n\n{repeated}")).unwrap();
        let report = query(&args, 1);
        assert!(report.starts_with("kickoff does not adhere: "));
        for (line, name) in [
            (5, "read-first"),
            (5, "notes-file"),
            (5, "spine-run"),
            (7, "dummy-shape"),
            (7, "review-halts"),
            (7, "close-out"),
        ] {
            let rule = rules
                .lines()
                .find(|r| r.split('\t').next() == Some(name))
                .unwrap();
            let reason = rule.split('\t').nth(2).unwrap();
            assert!(
                report.contains(&format!(
                    "line {line}: restates {name}, carried by {reason}"
                )),
                "{report}"
            );
        }
    }
}

#[test]
fn slot_inventory_offsets_each_port_by_the_slot_number() {
    let inventory = query(&["slot", "status"], 0);
    let mut lines = inventory.lines();
    assert_eq!(
        lines.next(),
        Some("example-app: 6 slots, compose docker/docker-compose.slot.yml")
    );
    for slot in 1..=6 {
        let ports = [
            ("BACKEND_PORT", 3100),
            ("MINIO_API_PORT", 9000),
            ("MINIO_CONSOLE_PORT", 9100),
            ("PG_PORT", 5432),
            ("SLOT_ADMIN_PORT", 5173),
            ("SLOT_METRO_PORT", 8081),
            ("SUPABASE_AUTH_PORT", 9999),
        ]
        .map(|(key, port)| format!("{key}={}", port + slot))
        .join(" ");
        assert_eq!(lines.next().unwrap(), format!("  slot {slot}: {ports}"));
    }
    assert!(lines.eq([
        "example-client: none",
        "example-notes: none",
        "slopmeister: none"
    ]));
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

#[test]
fn merge_tree_prerequisite() {
    let skill = include_str!("../../../assets/skills/merge/SKILL.md");
    let plot = include_str!("../../../assets/plots/slopmeister/project.md");
    assert!(plot.contains("`merge_method=squash`"));
    let command = |heading: &str| {
        skill
            .split_once(heading)
            .unwrap()
            .1
            .split("```")
            .nth(1)
            .unwrap()
            .trim()
    };
    let merge = command("### 3. ");
    let block = command("## Slopmeister merge-tree proof");
    assert!(
        !block
            .split_whitespace()
            .any(|word| word.trim_start_matches('\'') == "rm")
    );
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let setup = r#"
set -eu
git init -q -b main repo
cd repo
git config user.name Test
git config user.email test@example.test
git config "url.file://$PWD.insteadOf" "https://github.com/sample/repo.git"
git commit -qm root --allow-empty
git checkout -qb topic
touch topic
git add topic
git commit -qm topic
merge_head=$(git rev-parse HEAD)
git checkout -q main
touch base
git add base
git commit -qm base
git update-ref refs/remotes/origin/main HEAD
git symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/main
expected=$(git merge-tree --write-tree HEAD "$merge_head")
common=$(git rev-parse --path-format=absolute --git-common-dir)
merge_repository=sample/repo
merge_base=main
merge_number=42
merge_method=squash
gh() {
    case "$1 $2" in
        "pr view") echo "OPEN ${base:-main} ${head:-$merge_head} false MERGEABLE" ;;
        "pr merge") echo "$*" >>"$HOME/merges" ;;
        "api --hostname")
            case "$6" in
                .status) echo "$comparison" ;;
                *) echo "${overlap:-$4}" ;;
            esac ;;
        *) return 1 ;;
    esac
}
slop() {
    [ "$PWD" != "$HOME/repo" ] && [ -f topic ] && [ -f base ] &&
    [ "$(git rev-parse HEAD)" = "$merge_head" ] &&
    [ "$(git write-tree)" = "$expected" ] &&
    [ "$(git rev-parse --path-format=absolute --git-common-dir)" = "$common" ] || return 1
    echo "$*" >>"$HOME/calls"
    [ "$*" != "$fail" ]
}
refs=$(git for-each-ref)
trees=$(git worktree list --porcelain)
proof() {
"#;
    let cases = r#"
}
check() {
    comparison=$1 merge_proof=$2 fail=$3
    : >"$HOME/calls"
    : >"$HOME/merges"
    if proof; then result=pass; else result=fail; fi
    [ "$result" = "$4" ]
    if [ "$result" = pass ]; then
        [ "$(cat "$HOME/merges")" = "pr merge 42 --repo github.com/sample/repo --squash --match-head-commit $merge_head" ]
    else
        [ ! -s "$HOME/merges" ]
    fi
    [ "$(cat "$HOME/calls")" = "$5" ]
    [ "$(git for-each-ref)" = "$refs" ]
    [ "$(git worktree list --porcelain)" = "$trees" ]
    [ -z "$(ls -A "$TMPDIR")" ]
}
both='quality
render
render --check'
check ahead ci none pass ''
(head=stale check ahead ci none fail '')
(base=other check ahead ci none fail '')
check ahead failed none fail ''
check behind ci none fail ''
[ ! -e .git/FETCH_HEAD ]
check diverged bootstrap none fail ''
check diverged ci none pass "$both"
(overlap=shared check diverged ci none fail "$both")
check diverged ci quality fail quality
check diverged ci render fail 'quality
render'
check diverged ci 'render --check' fail "$both"
git update-ref refs/remotes/origin/main "$merge_head"
refs=$(git for-each-ref)
check diverged ci none fail ''
"#;
    let out = sandbox
        .command("/bin/sh")
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args(["-c", &format!("{setup}{block} && {merge}{cases}")])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}
