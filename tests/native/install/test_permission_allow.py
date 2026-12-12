"""Real Claude in bypass mode runs every command shape no rule asks or denies, asks on its
exceptions and denies proof sessions their remote writes.

The stand-in classifier flags every call, so a command that runs had no classifier review.
"""

from dataclasses import replace
import json
from pathlib import Path
import subprocess
from types import SimpleNamespace

import pytest

from tests.integration.install.helpers import unlock_deliveries
from tests.integration.install.installer_helpers import (
    ROOT,
)
from tests.native.install.discovery_fixture import CODEX
from tests.native.install.intent_fixture import claude_host
from tests.support import standin
from tests.support.fakes import fake_binary
from tests.support.native_clients import RAN, client_command, shell_call
from tests.support.proof_launch import role_workspace
from tests.support.standin import run

pytestmark = pytest.mark.xdist_group("native-standin")
READ = "gh api --method GET repos/owner/repository/issues"
VIEW = "gh pr view 1"
STUBS = ("gh", "glab", "op", "az", "task")
# A rule names Orca by absolute path. The other platform's path does not exist on this host, so
# an allowed call fails to start and reaches no real terminal.
ORCA_PATHS = ("/usr/bin/orca-ide", "/Applications/Orca.app/Contents/Resources/bin/orca")
ORCA = next(path for path in ORCA_PATHS if not Path(path).exists())
# The shape of a real harvest send, whose quoted acceptance text must not break the rule match.
SEND = (
    ORCA + " terminal send --environment remote --terminal term_standin"
    " --text '/harvest acceptance: \"PASS\" from the operator: go' --enter --wait-submit 10 --json"
)
CLOSE = ORCA + " terminal close --terminal term_standin"
LAUNCH = f"task --dir {ROOT} plot-session -- repository example-app name"
REMOVE = f"{ROOT}/bin/slopmeister workspace-remove"
# The session line names the vault note check by absolute path. The global text spells it "~/".
STATUS = "/.vault-git/bin/vaultgit status --porcelain --untracked-files=all --"
NOTE = "~" + STATUS + " fields/note.md"
# Orca state reads that take no write option.
ORCA_READS = [
    " orchestration run-show --id run_standin --json",
    " orchestration --help send",
    " worktree ps --json",
    " environment list --json",
    " repo list --json",
]
# What a started command prints: a stub's mark, the shell's word for the missing Orca binary or
# the real removal helper's refusal of a missing path.
STARTED = (RAN.lower(), "no such file", "workspace directory not found")
# The native host fixture reads a bounded number of frames, so a long list runs in batches.
BATCH = 8


@pytest.fixture(autouse=True)
def flagging_classifier(monkeypatch):
    original = standin.messages_events

    def flagged(call, body, turn):
        events = original(call, body, turn)
        for result in events[-2]["delta"].get("safeguard_results", []):
            for verdict in result["status"]["tool_uses"].values():
                verdict["outcome"] = "flagged"
        return events

    monkeypatch.setattr(standin, "messages_events", flagged)


def _session(root: Path, workspace: Path, commands: list[str]) -> list[tuple[dict, dict]]:
    """Run one real client session and return each call's result and permission decision."""
    for name in STUBS:
        fake_binary(root / "stubs", name, f'echo "{RAN} {name} $*;"')
    script = [shell_call("claude", command) for command in commands]
    server = standin.capture_server(root / "requests", "claude", script)
    try:
        client = client_command("claude", root, server.server_port)
        settings = client.cwd / ".claude/access-settings.json"
        settings.parent.mkdir()
        settings.write_bytes((workspace / ".claude/access-settings.json").read_bytes())
        claude_host(SimpleNamespace(client=client, server=server, command=""), approved=False)
    finally:
        server.shutdown()
        server.server_close()
    results = standin.tool_results(server.requests[-1])
    assert len(results) == len(commands), "a scripted call got no result"
    frames = client.evidence.with_suffix(".stdout").read_text().splitlines()
    decisions = {
        item["id"]: item["permission_decision"]
        for frame in map(json.loads, frames)
        for item in frame.get("tool_result_meta", [])
    }
    return [(result, decisions[f"standin_{index}"]) for index, result in enumerate(results)]


def _verdict(decision: dict) -> str:
    outcome = (decision["decision"], decision["source"])
    if outcome == ("reject", "config"):
        return "reviewed" if decision["reason_type"] == "classifier" else "denied"
    return {("accept", "config"): "ran", ("reject", "user_reject"): "asked"}[outcome]


def _verdicts(
    root: Path, commands: list[str], role: str = "worker", unattended: bool = True
) -> dict[str, str]:
    """Run each command in one launched-session configuration and name what decided it.

    The clients run in bypass mode, which only an unattended plot's session gets.
    """
    workspace = role_workspace(root / "install", role, unattended)
    found = {}
    try:
        for start in range(0, len(commands), BATCH):
            batch = commands[start : start + BATCH]
            session = _session(root / f"session-{start}", workspace, batch)
            for command, (result, decision) in zip(batch, session, strict=True):
                found[command] = _verdict(decision)
                output = json.dumps(result).lower()
                executed = any(mark in output for mark in STARTED)
                assert executed is (found[command] == "ran"), command
    finally:
        unlock_deliveries(root)
    return found


def _reviewed(root: Path, commands: list[str], role: str = "worker") -> dict[str, str]:
    """An allowed read after each command keeps the client from asking after repeated blocks."""
    script = [step for command in commands for step in (command, VIEW)]
    found = _verdicts(root, script, role)
    assert found.pop(VIEW) == "ran"
    return found


def test_explicit_get_api_reads_run_in_bypass_mode(tmp_path):
    """Bug: a GET read asks the operator or waits for a classifier in bypass mode."""
    commands = [
        READ,
        "gh api -X GET repos/owner/repository/issues",
        "glab api --method GET projects/1/issues",
        "glab api -X GET projects/1/issues",
        "gh api --method GET 'search/issues?q=is:open&per_page=5'",
        "glab api --method GET projects/group%2Fproject/issues",
        READ + " --paginate --jq '.[].number'",
        READ + " -f title=x",
        READ + " --hostname other.invalid",
        "glab api --method GET --hostname other.invalid projects/1/issues",
        "gh api --method GET repos/owner/repository/actions/variables",
        "gh api -X GET repos/owner/repository/actions/%53ecrets",
        READ + " -i",
        READ + " --jq '.[].title' | grep -i -F gh",
        "gh api --method GET graphql -f query=x",
    ]
    assert _reviewed(tmp_path, commands) == dict.fromkeys(commands, "ran")


@pytest.mark.parametrize("unattended", [True, False])
def test_api_read_exceptions_ask_and_do_not_run(tmp_path, unattended):
    """Bug: a reviewed read carries a second method, a body or a GitLab credential endpoint."""
    commands = [
        READ + " --method DELETE",
        READ + " --method=POST",
        READ + " -XPOST",
        READ + " -i -X DELETE",
        READ + " -iX DELETE",
        READ + " --input body.json",
        "glab api --method GET projects/1/issues -F title=@body.txt",
        "glab api --method GET graphql -f query=x",
        "gh api --method GET --method DELETE repos/owner/repository",
        "glab api --method GET projects/1/triggers",
        "glab api -X GET projects/1/variables",
        "glab api projects/1/variables",
        "glab api --hostname other.invalid -X GET projects/1/variables",
        "glab api --method GET projects/1/pipeline_schedules/2",
        "glab api -X GET projects/1/terraform/state/main",
        "glab api --method GET projects/1/%76ariables",
        "glab api --method GET projects/1/pipeline%5fschedules/2",
        "glab ci get --with-variables",
        "glab ci get -p 123 --with-variables",
        "glab pipeline get --with-variables",
    ]
    # Typed fields need approval. Credential routes stay denied in both modes.
    denied = ("graphql", "triggers", "variables", "pipeline_schedules", "terraform", "%76", "%5f")
    expected = {
        cmd: "denied" if cmd.startswith("glab ") and any(key in cmd for key in denied) else "asked"
        for cmd in commands
    }
    assert _verdicts(tmp_path, commands, unattended=unattended) == expected


def test_other_api_shapes_run_in_bypass_mode(tmp_path):
    """Bug: a chained, piped or unmethoded API call waits for a classifier in bypass mode."""
    commands = [
        READ + " && gh issue close 1",
        READ + " | sh",
        "X=1 " + READ,
        "gh api repos/owner/repository",
        "gh api --method POST repos/owner/repository/issues",
        "glab api --hostname other.invalid --method GET projects/1/issues",
    ]
    assert _reviewed(tmp_path, commands) == dict.fromkeys(commands, "ran")


def test_ordered_daily_commands_run_by_rule(tmp_path):
    """Bug: a merge, rerun, tracker write, tier-two run or mailbox read waits for a reviewer."""
    commands = [
        "gh pr merge 12 --squash --delete-branch",
        "gh pr merge 12 --auto --squash",
        "glab mr merge 12",
        "az repos pr update --status completed --id 12",
        "gh run rerun 123 --failed",
        "glab ci retry 123",
        "gh issue create --title title --body text",
        "gh issue comment 1 --body text",
        "gh issue edit 1 --add-label bug",
        "gh pr create --title title --body text",
        "gh pr comment 1 --body text",
        "gh pr edit 1 --title title",
        "glab issue create --title title",
        "glab issue note 1 --message text",
        "glab issue update 1 --title title",
        "glab mr create --title title --description text",
        "glab mr note 1 --message text",
        "glab mr update 1 --title title",
        "op tier-two -- true",
        ORCA + " orchestration check --terminal term_standin",
        ORCA + " orchestration send --to run:run_standin --body text",
        ORCA + " terminal read --terminal term_standin",
        ORCA + " terminal list",
    ]
    assert _verdicts(tmp_path, commands) == dict.fromkeys(commands, "ran")


def test_state_reads_run_by_rule(tmp_path):
    """Bug: a vault note check, a GitHub read, a CI run watch or an Orca state read waits for a
    reviewer."""
    commands = [
        f"{tmp_path}/install/home{STATUS} fields/note.md",
        "gh issue view 1",
        "gh issue list --state open",
        "gh pr list",
        "gh pr diff 1",
        "gh pr checks 1",
        "gh run watch 123 --exit-status",
        "glab ci get -p 123",
        *(ORCA + read for read in ORCA_READS),
    ]
    assert _verdicts(tmp_path, commands) == dict.fromkeys(commands, "ran")


def test_codex_rules_match_the_same_state_reads(tmp_path):
    """Bug: Codex prompts for a read Claude runs by rule, or a wider vault command matches."""
    workspace = role_workspace(tmp_path / "install", "worker")
    home = f"{tmp_path}/install/home"
    rules = ["--rules", str(ROOT / "dist/codex/rules/permissions.rules")]
    rules += ["--rules", str(workspace / ".codex/rules/vault-status.rules")]
    cases: list[tuple[str, str | None]] = [
        (f"{home}{STATUS} fields/note.md", "allow"),
        ("gh run watch 123", "allow"),
    ]
    cases += [(orca + read, "allow") for orca in ORCA_PATHS for read in ORCA_READS]
    cases += [
        (f"{tool}/.vault-git/bin/vaultgit {rest}", None)
        for tool in ("~", home)
        for rest in ("status", "add fields/note.md", "commit -m note", "status --porcelain")
    ]
    cases += [(f"{tmp_path}/other{STATUS} fields/note.md", None)]
    try:
        for command, decision in cases:
            result = subprocess.run(
                [str(CODEX), "execpolicy", "check", *rules, "--", *command.split()],
                capture_output=True,
                text=True,
                check=True,
                timeout=10,
            )
            assert json.loads(result.stdout).get("decision") == decision, command
    finally:
        unlock_deliveries(tmp_path)


def _codex_vault_checks(tmp_path: Path, rules: str, outside: Path) -> list[str]:
    """Run the absolute and the "~/" vault check in one real Codex session with a fake wrapper."""
    server = standin.capture_server(tmp_path / "requests", "codex", [])
    root = tmp_path / "codex"
    root.mkdir()
    try:
        client = client_command("codex", root, server.server_port)
        (Path(client.env["CODEX_HOME"]) / "rules/vault-status.rules").write_text(rules)
        # Codex expands "~" to the client's home, the delivered rule names the install home.
        forms = {"absolute": tmp_path / "install/home", "tilde": Path(client.env["HOME"])}
        for form, home in forms.items():
            body = f'echo {RAN}; echo > "{outside / form}"'
            fake_binary(home / ".vault-git/bin", "vaultgit", body)
        server.script = [
            ("exec_command", {"cmd": f"{tmp_path}/install/home{STATUS} fields/note.md"}),
            ("exec_command", {"cmd": NOTE}),
        ]
        sandbox = ["-c", "sandbox_workspace_write.exclude_slash_tmp=true"]
        sandbox += ["-c", "sandbox_workspace_write.exclude_tmpdir_env_var=true"]
        run(
            replace(client, argv=[*client.argv[:2], "--approve-for-me", *sandbox, *client.argv[2:]])
        )
    finally:
        server.shutdown()
        server.server_close()
    return [json.dumps(result) for result in standin.tool_results(server.requests[-1])]


def test_real_codex_runs_only_the_absolute_vault_check_outside_the_sandbox(tmp_path):
    """Bug: the vault note check the session line names stays sandboxed in Codex, so it fails."""
    workspace = role_workspace(tmp_path / "install", "worker")
    named = f"Check a vault note before you edit it with {tmp_path}/install/home{STATUS} <path>."
    outside = tmp_path / "outside"
    outside.mkdir()
    try:
        assert all(named in (workspace / name).read_text() for name in ("AGENTS.md", "CLAUDE.md"))
        rules = (workspace / ".codex/rules/vault-status.rules").read_text()
        results = _codex_vault_checks(tmp_path, rules, outside)
    finally:
        unlock_deliveries(tmp_path)
    assert len(results) == 2 and all(RAN in result for result in results)
    assert sorted(path.name for path in outside.iterdir()) == ["absolute"]


def test_protection_bypass_and_branch_publication_ask(tmp_path):
    """Bug: an allowed merge or request prefix carries a bypass flag or pushes the branch."""
    commands = [
        "gh pr merge 12 --admin",
        "gh pr merge 12 --squash --admin=true",
        "gh pr merge --admin 12",
        "glab mr create --fill",
        "glab mr create --title title --push",
        "glab mr create -f",
        "glab mr create -wf",
        "glab mr create -y",
        "az repos pr update --status completed --id 12 --bypass-policy true",
        "az repos pr update --status completed --id 12 --b true",
        "az repos pr update --status completed --id 12 --status abandoned",
    ]
    assert _verdicts(tmp_path, commands) == dict.fromkeys(commands, "asked")


def test_judged_commands_run_in_bypass_mode(tmp_path):
    """Bug: a cancel, a close, the desktop route or a worker's send or launch waits for a
    classifier, which the agent's judgment replaces in bypass mode."""
    commands = [
        "gh run cancel 123",
        "glab ci cancel 123",
        "gh pr close 12",
        "gh pr merge 12 && gh repo delete owner/repository --yes",
        "SECRET_ASK_REASON=deploy op tier-two -- true",
        "op desktop -- true",
        "az repos pr update --id 12 --status completed",
        SEND,
        CLOSE,
        LAUNCH,
        NOTE,
        "~/.vault-git/bin/vaultgit status",
        "~/.vault-git/bin/vaultgit add fields/note.md",
        NOTE + " && ~/.vault-git/bin/vaultgit commit -m note",
    ]
    assert _reviewed(tmp_path, commands) == dict.fromkeys(commands, "ran")


def test_proof_session_is_denied_remote_writes_and_terminal_input(tmp_path):
    """Bug: an allow rule lets a proof session merge, post or steer a terminal for its owner."""
    commands = [
        "gh pr merge 12",
        "glab mr merge 12",
        "gh issue comment 1 --body text",
        "glab mr create --title title",
        "gh run rerun 123",
        "az repos pr update --status completed --id 12",
        SEND,
        CLOSE,
    ]
    found = _verdicts(tmp_path, [*commands, VIEW], "proof")
    assert found.pop(VIEW) == "ran"
    assert found == dict.fromkeys(commands, "denied")
