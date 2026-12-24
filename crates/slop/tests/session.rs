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
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("cd ~/.config/ikarus/overlay"),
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
fn merge_step_guards() {
    let skill = include_str!("../../../assets/skills/merge/SKILL.md");
    let base = include_str!("../../../assets/skills/merge/base.md");
    let red_gate = include_str!("../../../assets/skills/merge/red-gate.md");
    let plot = include_str!("../../../assets/plots/slopmeister/project.md");
    assert!(plot.contains("`merge_method=squash`"));
    assert!(plot.contains("`merge_dropped=mac:tests`"));
    assert!(!plot.contains("merge-tree-proof"));
    for (name, doc) in [
        ("SKILL.md", skill),
        ("base.md", base),
        ("red-gate.md", red_gate),
    ] {
        for banned in [
            "rm -rf",
            "rm -f",
            "mktemp",
            "merge_scratch",
            "git worktree",
            "Slopmeister merge-tree",
        ] {
            assert!(!doc.contains(banned), "{name} still contains {banned}");
        }
        for (index, part) in doc.split("```").enumerate() {
            if index % 2 == 1 {
                assert!(
                    !part
                        .split_whitespace()
                        .any(|word| word.trim_matches('\'') == "rm"),
                    "{name} code block invokes rm"
                );
            }
        }
    }
    let merge = skill
        .split_once("### 3. ")
        .unwrap()
        .1
        .split("```")
        .nth(1)
        .unwrap()
        .trim();
    assert!(
        std::process::Command::new("jq")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success()),
        "jq is required on PATH for merge_step_guards"
    );
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let setup = r#"
set -eu
merge_repository=sample/repo
merge_base=main
merge_number=42
merge_head=0123456789abcdef0123456789abcdef01234567
merge_method=squash
merge_body_file=
sleep() {
    echo "$*" >>"$HOME/sleeps"
}
gh() {
    case "$1 $2" in
        "pr view")
            shift 2
            num=$1
            shift
            repo= fields= expr=
            while [ $# -gt 0 ]; do
                case "$1" in
                    --repo) repo=$2; shift 2 ;;
                    --json) fields=$2; shift 2 ;;
                    --jq) expr=$2; shift 2 ;;
                    *) return 1 ;;
                esac
            done
            [ "$num" = "$merge_number" ] && [ "$repo" = "github.com/$merge_repository" ] || return 1
            [ -n "$fields" ] && [ -n "$expr" ] || return 1
            echo "$fields" >>"$HOME/view_fields"
            attempt=1
            if [ -f "$HOME/attempt" ]; then
                attempt=$(($(cat "$HOME/attempt") + 1))
            fi
            echo "$attempt" >"$HOME/attempt"
            cur_mergeable=$mergeable
            cur_merge_state=$merge_state
            if [ "${recover_on_second:-0}" = 1 ] && [ "$attempt" -ge 2 ]; then
                cur_mergeable=MERGEABLE
                cur_merge_state=CLEAN
            fi
            raw=$(jq -n \
                --arg state "$state" \
                --arg base "$base" \
                --arg head "$head" \
                --argjson cross "$cross" \
                --arg mergeable "$cur_mergeable" \
                --arg mergeStateStatus "$cur_merge_state" \
                --argjson rollup "$rollup" \
                '{state:$state, baseRefName:$base, headRefOid:$head, isCrossRepository:$cross, mergeable:$mergeable, mergeStateStatus:$mergeStateStatus, statusCheckRollup:$rollup}')
            if [ "${omit_rollup:-0}" = 1 ]; then
                raw=$(printf '%s' "$raw" | jq 'del(.statusCheckRollup)')
            fi
            projected=$(printf '%s' "$raw" | jq --arg f "$fields" '($f | split(",")) as $k | with_entries(select(.key as $x | $k | index($x)))')
            printf '%s' "$projected" | jq -er "$expr"
            ;;
        "pr merge")
            printf '%s\n' "$@" >>"$HOME/merges"
            ;;
        "api --hostname")
            [ "$3" = "github.com" ] || return 1
            endpoint=$4
            [ "$5" = "--jq" ] || return 1
            expr=$6
            case "$expr" in
                .status)
                    printf '{"status":%s}' "$(jq -Rn --arg s "$comparison" '$s')" | jq -er "$expr"
                    ;;
                *)
                    if [ "${file_limit:-0}" = 1 ]; then
                        printf '%s' '{"files":[]}' | jq -er '(.files = [range(300) | {filename: "f\(.)"}]) | '"$expr"
                    else
                        case "$endpoint" in
                            *"$merge_base...$merge_head") files=$ours_files ;;
                            *"$merge_head...$merge_base") files=$theirs_files ;;
                            *) return 1 ;;
                        esac
                        printf '{"files":%s}' "$files" | jq -er "$expr"
                    fi
                    ;;
            esac
            ;;
        *) return 1 ;;
    esac
}
run_step() {
"#;
    let cases = r#"
}
pass_rollup='[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"},{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SKIPPED"}]'
status_pass_rollup='[{"__typename":"StatusContext","state":"SUCCESS"}]'
fail_rollup='[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"},{"__typename":"CheckRun","status":"COMPLETED","conclusion":"FAILURE"}]'
pending_rollup='[{"__typename":"CheckRun","status":"IN_PROGRESS","conclusion":null}]'
status_fail_rollup='[{"__typename":"StatusContext","state":"FAILURE"}]'
status_expected_rollup='[{"__typename":"StatusContext","state":"EXPECTED"}]'
skipped_rollup='[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SKIPPED"}]'
neutral_rollup='[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"NEUTRAL"}]'
unknown_type_rollup='[{"__typename":"OtherCheck","status":"COMPLETED","conclusion":"SUCCESS"}]'
empty_rollup='[]'
null_rollup='null'
reset_defaults() {
    merge_repository=sample/repo
    merge_base=main
    merge_number=42
    merge_head=0123456789abcdef0123456789abcdef01234567
    merge_proof=ci
    merge_method=squash
    merge_body_file=
    merge_dropped=
    state=OPEN
    base=main
    head=$merge_head
    cross=false
    mergeable=MERGEABLE
    merge_state=CLEAN
    rollup=$pass_rollup
    omit_rollup=0
    recover_on_second=0
    comparison=ahead
    ours_files='[{"filename":"a.rs"}]'
    theirs_files='[{"filename":"b.rs"}]'
    file_limit=0
}
expect_pass() {
    expected_merge=$1
    expected_sleeps=$2
    : >"$HOME/merges"
    : >"$HOME/sleeps"
    : >"$HOME/view_fields"
    rm -f "$HOME/attempt"
    run_step >"$HOME/out" 2>"$HOME/err"
    [ "$(paste -sd '|' "$HOME/merges")" = "$expected_merge" ]
    [ "$(wc -l <"$HOME/sleeps" | tr -d ' ')" = "$expected_sleeps" ]
    grep -qx 'state,baseRefName,headRefOid,isCrossRepository,mergeable,mergeStateStatus,statusCheckRollup' "$HOME/view_fields"
}
expect_fail() {
    expected_err=$1
    expected_sleeps=$2
    : >"$HOME/merges"
    : >"$HOME/sleeps"
    rm -f "$HOME/attempt"
    if run_step >"$HOME/out" 2>"$HOME/err"; then
        echo "unexpected pass for $expected_err" >&2
        exit 1
    fi
    [ ! -s "$HOME/merges" ]
    grep -F "MERGE REFUSED: $expected_err" "$HOME/err" >/dev/null || {
        echo "expected '$expected_err', got: $(cat "$HOME/err")" >&2
        exit 1
    }
    [ "$(wc -l <"$HOME/sleeps" | tr -d ' ')" = "$expected_sleeps" ]
}

# Happy paths
reset_defaults
expect_pass "pr|merge|42|--repo|github.com/sample/repo|--squash|--match-head-commit|$merge_head" 0

reset_defaults
merge_method=
printf 'body\n' >"$HOME/my body.txt"
merge_body_file="$HOME/my body.txt"
comparison=identical
expect_pass "pr|merge|42|--repo|github.com/sample/repo|--merge|--match-head-commit|$merge_head|--body-file|$HOME/my body.txt" 0

reset_defaults
merge_state=HAS_HOOKS
rollup=$status_pass_rollup
expect_pass "pr|merge|42|--repo|github.com/sample/repo|--squash|--match-head-commit|$merge_head" 0

reset_defaults
merge_proof=bootstrap
rollup=$empty_rollup
expect_pass "pr|merge|42|--repo|github.com/sample/repo|--squash|--match-head-commit|$merge_head" 0

reset_defaults
merge_proof=bootstrap
comparison=identical
rollup=$empty_rollup
expect_pass "pr|merge|42|--repo|github.com/sample/repo|--squash|--match-head-commit|$merge_head" 0

reset_defaults
comparison=diverged
expect_pass "pr|merge|42|--repo|github.com/sample/repo|--squash|--match-head-commit|$merge_head" 0

reset_defaults
mergeable=UNKNOWN
merge_state=UNKNOWN
recover_on_second=1
expect_pass "pr|merge|42|--repo|github.com/sample/repo|--squash|--match-head-commit|$merge_head" 1

# A job that GitHub dropped, replaced by the commit status of a local run
check() { printf '{"__typename":"CheckRun","name":"%s","status":"COMPLETED","conclusion":"%s"}' "$1" "$2"; }
local_run() { printf '{"__typename":"StatusContext","context":"%s","state":"%s"}' "$1" "$2"; }
dropped() {
    reset_defaults
    merge_dropped=mac:tests
    merge_state=UNSTABLE
    rollup="[$(check tests SUCCESS),$(check attest SKIPPED),$1]"
}
dropped "$(check mac CANCELLED),$(local_run mac-local SUCCESS)"
expect_pass "pr|merge|42|--repo|github.com/sample/repo|--squash|--match-head-commit|$merge_head" 0
merge_state=BLOCKED
expect_fail 'PR is not MERGEABLE or merge state is not ready' 0
merge_state=UNSTABLE; cross=true
expect_fail 'PR state, base, head or repository identity changed' 0
cross=false
for names in '' mac mac: :tests build:tests; do
    merge_dropped=$names
    expect_fail 'PR has failing, pending or unknown checks' 0
done
merge_dropped='mac:tests" or true or "'
expect_fail 'invalid merge_dropped' 0
for refused in \
    "$(check mac CANCELLED)" \
    "$(check mac CANCELLED),$(local_run mac-local PENDING)" \
    "$(check mac CANCELLED),$(local_run other SUCCESS)" \
    "$(check mac CANCELLED),$(check mac-local SUCCESS)" \
    "$(check mac FAILURE),$(local_run mac-local SUCCESS)" \
    "$(check mac CANCELLED),$(check mac FAILURE),$(local_run mac-local SUCCESS)" \
    "$(check mac CANCELLED),$(check build CANCELLED),$(local_run mac-local SUCCESS)" \
    "$(check build CANCELLED),$(local_run mac-local SUCCESS)"
do
    dropped "$refused"
    expect_fail 'PR has failing, pending or unknown checks' 0
done
dropped "$(check mac CANCELLED),$(local_run mac-local SUCCESS)"
rollup="[$(check tests SKIPPED),$(check mac CANCELLED),$(local_run mac-local SUCCESS)]"
expect_fail 'PR has failing, pending or unknown checks' 0

# Identity, state, mergeability and check refusals
reset_defaults; head=ffffffffffffffffffffffffffffffffffffffff
expect_fail 'PR state, base, head or repository identity changed' 0

reset_defaults; base=other
expect_fail 'PR state, base, head or repository identity changed' 0

reset_defaults; state=CLOSED
expect_fail 'PR state, base, head or repository identity changed' 0

reset_defaults; cross=true
expect_fail 'PR state, base, head or repository identity changed' 0

reset_defaults; mergeable=CONFLICTING; merge_state=DIRTY
expect_fail 'PR is not MERGEABLE or merge state is not ready' 0

reset_defaults; merge_state=BLOCKED
expect_fail 'PR is not MERGEABLE or merge state is not ready' 0

reset_defaults; merge_state=DRAFT
expect_fail 'PR is not MERGEABLE or merge state is not ready' 0

reset_defaults; merge_state=UNSTABLE
expect_fail 'PR is not MERGEABLE or merge state is not ready' 0

reset_defaults; mergeable=UNKNOWN; merge_state=UNKNOWN
expect_fail 'mergeability remains UNKNOWN' 2

reset_defaults; mergeable=UNKNOWN; merge_state=UNKNOWN; rollup=$fail_rollup
expect_fail 'PR has failing, pending or unknown checks' 0

reset_defaults; rollup=$fail_rollup
expect_fail 'PR has failing, pending or unknown checks' 0

reset_defaults; rollup=$pending_rollup
expect_fail 'PR has failing, pending or unknown checks' 0

reset_defaults; rollup=$status_fail_rollup
expect_fail 'PR has failing, pending or unknown checks' 0

reset_defaults; rollup=$status_expected_rollup
expect_fail 'PR has failing, pending or unknown checks' 0

reset_defaults; rollup=$unknown_type_rollup
expect_fail 'PR has failing, pending or unknown checks' 0

reset_defaults; rollup=$null_rollup
expect_fail 'PR has failing, pending or unknown checks' 0

reset_defaults; merge_proof=bootstrap; rollup=$null_rollup
expect_fail 'PR has failing, pending or unknown checks' 0

reset_defaults; merge_proof=bootstrap; omit_rollup=1
expect_fail 'PR has failing, pending or unknown checks' 0

reset_defaults; rollup=$empty_rollup
expect_fail 'no PR checks reported for ci proof' 0

reset_defaults; rollup=$skipped_rollup
expect_fail 'all PR checks were skipped' 0

reset_defaults; rollup=$neutral_rollup
expect_fail 'all PR checks were skipped' 0

reset_defaults; merge_proof=bootstrap; rollup=$skipped_rollup
expect_fail 'all PR checks were skipped' 0

reset_defaults; merge_proof=bootstrap; rollup=$pass_rollup
expect_fail 'bootstrap proof requires zero checks reported' 0

# Base comparison and overlap refusals
reset_defaults; comparison=behind
expect_fail 'checked head is behind the base' 0

reset_defaults; merge_proof=bootstrap; rollup=$empty_rollup; comparison=diverged
expect_fail 'diverged base needs fresh bootstrap proof' 0

reset_defaults; comparison=diverged; theirs_files='[{"filename":"a.rs"}]'
expect_fail 'both sides changed the files above, update the branch from the base' 0

reset_defaults; comparison=diverged; file_limit=1
expect_fail 'changed file lists are unavailable or too long, update the branch from the base' 0

# Input validation refusals
reset_defaults; merge_proof=other
expect_fail 'proof route must be ci or bootstrap' 0

reset_defaults; merge_method=rebase
expect_fail 'merge method must be merge or squash' 0

reset_defaults; merge_body_file="$HOME/missing-body.txt"
expect_fail 'unreadable body' 0

reset_defaults; merge_number='https://github.com/evil/repo/pull/1'
expect_fail 'invalid merge_number' 0

reset_defaults; merge_head=not-a-sha
expect_fail 'invalid merge_head' 0

reset_defaults; merge_repository='sample/repo/extra'
expect_fail 'invalid merge_repository' 0

reset_defaults; merge_base='main..other'
expect_fail 'invalid merge_base' 0

reset_defaults; merge_base='main%2fother'
expect_fail 'invalid merge_base' 0
"#;
    let out = sandbox
        .command("/bin/sh")
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args(["-c", &format!("{setup}{merge}{cases}")])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}
