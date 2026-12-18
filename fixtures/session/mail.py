"""Compare the CLI receipt and the actual Orca calls with the Python sender."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def send(cmd, operation, *args, workspace=None):
    with tempfile.TemporaryDirectory() as scratch:
        calls = Path(scratch) / "calls"
        config = Path(scratch) / ".slopmeister-config"
        config.mkdir()
        state = config / "state.json"
        state.write_text('{"manager_run":"paired:bot:Demo"}')
        state.chmod(0o600)
        env = dict(
            HOME=scratch,
            PATH=os.environ["PATH"],
            ORCA_TERMINAL_HANDLE="term_test",
            ORCA_ENVIRONMENT="wrong",
            PLOT_SESSION_ORCA=str(Path("fixtures/session/orca").resolve()),
            TEST_CALLS=str(calls),
        )
        if workspace is None:
            env["GIT_CEILING_DIRECTORIES"] = str(Path(scratch).parent)
        if "--check-leak" in args:
            rules = Path(scratch) / "patterns"
            rules.write_text("SYNTHETIC_99")
            rules.chmod(0o600)
            env["SLOPMEISTER_PRIVATE_PATTERNS"] = str(rules)
        result = subprocess.run(
            [*cmd, operation, "--workspace", workspace or scratch, *args],
            env=env,
            capture_output=True,
            timeout=10,
            input=b"ping" if "--body-file" in args else b"",
        )
        assert result.stdout, (result.returncode, result.stderr)
        receipt = json.loads(result.stdout)
        return (
            result.returncode,
            receipt.get("result", receipt),
            calls.read_text().splitlines() if calls.exists() else [],
        )


def compare(params, code, count, workspace=None):
    args = params.split()
    expected = send([sys.executable, "-m", "slopmeister.session.comm"], *args, workspace=workspace)
    assert expected[0] == code and len(expected[2]) == count, expected
    actual = send([sys.argv[1], "--json", "mail"], *args, workspace=workspace)
    if args[0] == "bot-clear-push" and code:
        # Rust gives the failed check and its remedy. Keep the receipt and transport identical.
        hint = "git status" if expected[1]["checks"]["head_match"] else "--head"
        assert hint in actual[1].pop("error")
        assert "nothing sent" in expected[1].pop("error")
    assert actual == expected, (expected, actual)
    return actual[1]


assert compare("send --to bot:Demo --subject test --body ping --wait-ms 0", 0, 1)["sent"]
assert (
    compare("send --subject test --body-file - --wait-ms 1", 0, 3)["received"][0]["body"]
    == "response"
)
assert compare("send --to run:run_other --subject uncertain --body ping", 1, 2)["sent"] == "unknown"
compare(
    "send --to paired:term_demo --retry-request req_1 --subject test --body ping --wait-ms 0", 0, 1
)
compare("bot-reply --host paired --to term_demo --subject test --body ping", 0, 1)
compare(
    "bot-clear-push --host local --to term_demo --head deadbee --subject test --body deadbee", 1, 0
)

with tempfile.TemporaryDirectory() as repo:

    def git(*args):
        return subprocess.check_output(
            ["git", "-c", "user.name=Demo", "-c", "user.email=demo@example.invalid", *args],
            cwd=repo,
            env={"HOME": repo, "PATH": os.environ["PATH"], "GIT_CONFIG_NOSYSTEM": "1"},
            timeout=10,
            text=True,
        ).strip()

    git("init", "--quiet")
    tracked = Path(repo) / "tracked"
    tracked.write_text("first")
    git("add", "tracked")
    git("commit", "-m", "Add tracked file")
    head = git("rev-parse", "HEAD")

    def clearance(sha):
        return (
            f"bot-clear-push --host local --to term_demo --head {sha} "
            f"--base {sha} --subject test --body {sha}"
        )

    gate = clearance(head)
    assert compare(gate, 0, 1, repo)["cleared"]
    tracked.write_text("second")
    assert not compare(gate, 1, 0, repo)["checks"]["clean_tree"]
    git("commit", "-am", "Change tracked file")
    assert not compare(gate, 1, 0, repo)["checks"]["head_match"]

    app = Path(repo) / "app"
    git("init", "--quiet", "--object-format=sha256", "-b", "trunk", "app")
    git("-C", "app", "commit", "--allow-empty", "-qm", "Start")
    git("-C", "app", "update-ref", "refs/remotes/origin/trunk", "HEAD")
    git("-C", "app", "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk")
    head = git("-C", "app", "rev-parse", "HEAD")
    code, receipt, calls = send(
        [sys.argv[1], "--json", "mail"],
        *clearance(head).split(),
        "--check-leak",
        workspace=app,
    )
    assert code == 0 and receipt["cleared"] and receipt["checks"]["leak_scan"] and len(calls) == 1
