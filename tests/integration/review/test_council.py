"""Council mode against stand-in member CLIs: default models, read-only flags, every
absent member named and never replaced, agy a member in client plots but never on paid
credits, and no member process left behind."""

from __future__ import annotations

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

import pytest

from slopmeister import paths
from slopmeister.check import ownership
from slopmeister.review import cli
from slopmeister.review import council as convener
from slopmeister.review.config import load_config

REPO = Path(__file__).resolve().parents[3]
# The member's environment keeps only PATH, HOME and a few locale keys, so the stand-in
# records its start and takes its behaviour through files below HOME.
STAND_IN = """#!/bin/sh
tool=$(basename "$0")
# One append per start, because members start at once and two appends can interleave.
printf '%s\n' "$(printf '%s' "$tool $*" | tr '\n' ' ')" >> "$HOME/starts"
account="${CLAUDE_CONFIG_DIR:-none} ${ORCA_CLAUDE_INJECTED_CONFIG_DIR:-none}"
printf '%s\n' "$tool $account" >> "$HOME/accounts"
printf '%s\n' "$tool ${CODEX_HOME:-none}" >> "$HOME/codex-homes"
mode=$(cat "$HOME/$tool.mode" 2>/dev/null || echo ok)
out='{"score": 7, "reason": "Readable and correct.", "improvements": ["Add a docstring."]}'
case $mode in
  fail) echo "model capacity reached" >&2; exit 3 ;;
  bad) out='{"score": 11, "reason": "Too good.", "improvements": []}' ;;
  sleep) sleep 60 & echo $! > "$HOME/$tool.child"; wait ;;
  helper) sleep 60 & echo $! > "$HOME/$tool.child" ;;
esac
if [ "$tool" = codex ]; then
  while [ $# -gt 0 ]; do
    [ "$1" = "--output-last-message" ] && printf '%s' "$out" > "$2"
    shift
  done
else
  printf '{"structured_output": %s}' "$out"
fi
"""
INDEX = """# Fields

## Engagements

| Name | ID |
|---|---|
| Example client | example-client |

## Own work

| Name | ID |
|---|---|
| Example notes | example-notes |
"""


@pytest.fixture
def council(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> dict:
    bin_dir, home, vault = tmp_path / "bin", tmp_path / "home", tmp_path / "vault"
    for folder in (bin_dir, home, vault / "fields"):
        folder.mkdir(parents=True, exist_ok=True)
    for tool in ("claude", "codex", "agy"):
        (bin_dir / tool).write_text(STAND_IN)
        (bin_dir / tool).chmod(0o755)
    (vault / "fields/_INDEX.md").write_text(INDEX)
    (tmp_path / "subject.md").write_text("Grade add.py.")
    monkeypatch.setenv("PATH", f"{bin_dir}:/usr/bin:/bin")
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("SLOPMEISTER_VAULT", str(vault))
    monkeypatch.chdir(tmp_path)
    return {"bin": bin_dir, "home": home, "tmp": tmp_path, "out": tmp_path / "out"}


def _convene(council: dict, *extra: str) -> tuple[int, dict[str, dict], str]:
    argv = ["council", "--prompt-file", str(council["tmp"] / "subject.md")]
    argv += ["--cwd", str(council["tmp"]), "--dir", str(council["out"]), *extra]
    code = cli.main(argv)
    round_dir = sorted(council["out"].glob("round-*"))[-1]
    results = {path.stem: json.loads(path.read_text()) for path in round_dir.glob("*.json")}
    return code, results, convener.table(council["out"])


def _starts(council: dict) -> list[str]:
    path = council["home"] / "starts"
    return path.read_text().splitlines() if path.exists() else []


def _gone(pid_file: Path) -> bool:
    return ownership.identity(int(pid_file.read_text())) is None


def test_each_tool_grades_on_its_default_model_with_read_only_flags(council):
    code, results, table = _convene(council)
    defaults = load_config().terms["default"]
    assert code == 0
    for tool in ("claude", "codex", "agy"):
        assert results[tool]["status"] == "scored"
        assert f"| {tool} | {defaults[tool][0]} | 7/10 | Readable and correct. |" in table
    starts = {line.split()[0]: line for line in _starts(council)}
    assert "--tools Read,Grep,Glob" in starts["claude"] and "--restricted" in starts["claude"]
    assert "--sandbox read-only" in starts["codex"] and "--disable hooks" in starts["codex"]
    assert "--mode plan --sandbox" in starts["agy"] and '"useG1Credits": false' in starts["agy"]


def test_only_the_claude_member_runs_on_the_account_selected_in_orca(council, monkeypatch):
    """Bug: the Claude member grades on the default login, or a gone account stops the round."""
    for key in (*paths.CLAUDE_ACCOUNT_KEYS, "ORCA_CLAUDE_PROFILE_POINTER"):
        monkeypatch.delenv(key, raising=False)
    account = council["tmp"] / "account"
    account.mkdir()
    selection = paths.claude_selection(council["home"])
    selection.parent.mkdir(parents=True)
    selection.write_text(f"{account}\n")
    _convene(council)
    accounts = sorted((council["home"] / "accounts").read_text().splitlines())
    assert accounts == ["agy none none", f"claude {account} {account}", "codex none none"]

    selection.write_text(f"{council['tmp'] / 'gone'}\n")
    _, results, _ = _convene(council)
    assert results["claude"]["status"] == "unavailable"
    assert "not an existing directory" in results["claude"]["reason"]
    assert results["codex"]["status"] == results["agy"]["status"] == "scored"


def test_members_grade_on_the_stores_their_session_carries(council, monkeypatch):
    """Bug: the council dropped both stores, so a member graded on a default login at its limit."""
    for key in (*paths.CLAUDE_ACCOUNT_KEYS, "ORCA_CLAUDE_PROFILE_POINTER"):
        monkeypatch.delenv(key, raising=False)
    claude, codex = council["tmp"] / "claude-store", council["tmp"] / "codex-store"
    claude.mkdir()
    codex.mkdir()
    # A worker launched on an Orca profile carries its store, and no selection file exists.
    monkeypatch.setenv("CLAUDE_CONFIG_DIR", str(claude))
    monkeypatch.setenv("CODEX_HOME", str(codex))
    code, results, _ = _convene(council)
    assert code == 0 and {result["status"] for result in results.values()} == {"scored"}
    accounts = sorted((council["home"] / "accounts").read_text().splitlines())
    assert accounts == ["agy none none", f"claude {claude} none", "codex none none"]
    homes = sorted((council["home"] / "codex-homes").read_text().splitlines())
    assert homes == ["agy none", "claude none", f"codex {codex}"]


def test_advanced_round_uses_only_the_advanced_models(council):
    _convene(council, "--advanced")
    advanced = load_config().terms["advanced"]
    for line in _starts(council):
        tool = line.split()[0]
        assert f"--model {advanced[tool][0]} " in line


def test_absent_member_is_named_and_never_replaced(council):
    (council["bin"] / "agy").unlink()
    (council["home"] / "codex.mode").write_text("fail")
    (council["home"] / "claude.mode").write_text("bad")
    _, results, table = _convene(council, "--skip", "claude")
    assert results["agy"] == results["agy"] | {"status": "unavailable"}
    assert "agy is not on PATH" in results["agy"]["reason"]
    assert results["codex"]["status"] == "unavailable"
    assert "exited 3: model capacity reached" in results["codex"]["reason"]
    assert results["claude"]["status"] == "left out"
    assert [line.split()[0] for line in _starts(council)] == ["codex"]
    assert "| unavailable |" in table and "| left out |" in table


def test_score_outside_the_scale_is_no_score(council):
    (council["home"] / "codex.mode").write_text("bad")
    _, results, table = _convene(council)
    assert results["codex"]["status"] == "no score"
    assert "| codex | " in table and "| no score | score outside 1 to 10: 11 |" in table


def test_agy_grades_in_a_client_plot_workspace(council):
    """Bug: a council in a client plot left agy out, so it ran with one or two members."""
    state = council["tmp"] / ".slopmeister-config/state.json"
    state.parent.mkdir()
    state.write_text(json.dumps({"plot": "example-client"}))
    _, results, _ = _convene(council)
    assert results["agy"]["status"] == "scored"
    assert "agy" in [line.split()[0] for line in _starts(council)]


def test_user_level_paid_credits_keep_agy_out(council):
    settings = convener.native.store(council["home"]) / "settings.json"
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps({"useG1Credits": True}))
    _, results, _ = _convene(council)
    assert results["agy"]["status"] == "unavailable" and "useG1Credits" in results["agy"]["reason"]
    assert "agy" not in [line.split()[0] for line in _starts(council)]


def test_timeout_and_left_helpers_stop_every_member_group(council, monkeypatch):
    monkeypatch.setenv("CROSS_TOOL_REVIEW_TIMEOUT_SECONDS", "5")
    (council["home"] / "claude.mode").write_text("sleep")
    (council["home"] / "agy.mode").write_text("helper")
    _, results, _ = _convene(council)
    assert results["claude"] == results["claude"] | {"status": "unavailable"}
    assert "timed out after 5s" in results["claude"]["reason"]
    assert results["agy"]["status"] == "scored"
    assert _gone(council["home"] / "claude.child") and _gone(council["home"] / "agy.child")


def test_terminating_the_command_stops_every_member_group(council):
    for tool in ("claude", "codex"):
        (council["home"] / f"{tool}.mode").write_text("sleep")
    argv = [sys.executable, "-m", "slopmeister", "review", "council", "--skip", "agy"]
    argv += ["--prompt-file", str(council["tmp"] / "subject.md"), "--dir", str(council["out"])]
    lead = subprocess.Popen(argv, cwd=REPO, env={**os.environ, "PYTHONPATH": str(REPO)})
    children = [council["home"] / f"{tool}.child" for tool in ("claude", "codex")]
    deadline = time.monotonic() + 20
    while not all(child.exists() for child in children) and time.monotonic() < deadline:
        time.sleep(0.1)
    lead.send_signal(signal.SIGTERM)
    assert lead.wait(timeout=20) == 128 + signal.SIGTERM
    assert all(_gone(child) for child in children)


def test_table_keeps_every_saved_round(council):
    _convene(council)
    _, _, table = _convene(council, "--round", "2")
    assert table.count("| 1 | ") == 3 and table.count("| 2 | ") == 3


def test_codex_member_turns_off_every_configured_mcp_server(council):
    """Bug: a server from the user's Codex configuration runs beside a read-only member."""
    (council["home"] / ".codex").mkdir()
    (council["home"] / ".codex/config.toml").write_text('[mcp_servers.home]\ncommand = "x"\n')
    (council["tmp"] / ".codex").mkdir()
    (council["tmp"] / ".codex/config.toml").write_text('[mcp_servers.site]\nurl = "https://s"\n')
    _convene(council)
    codex = next(line for line in _starts(council) if line.startswith("codex "))
    assert '"home"={enabled=false,command="disabled"}' in codex
    assert '"site"={enabled=false,url="disabled"}' in codex and "https://s" not in codex


def test_broken_codex_configuration_leaves_only_codex_unavailable(council):
    """Bug: one malformed configuration file ends the whole council."""
    (council["tmp"] / ".codex").mkdir()
    (council["tmp"] / ".codex/config.toml").write_text("not = [toml")
    code, results, _ = _convene(council)
    assert code == 0 and results["codex"]["status"] == "unavailable"
    assert results["claude"]["status"] == results["agy"]["status"] == "scored"


def test_saved_result_is_private_redacted_and_shown_without_control_characters(council):
    """Bug: a token in an improvement is saved, another user reads the result, or a member's
    escape sequence reaches the lead's terminal."""
    secret = "ghp_" + "a1B2" * 9
    out = {"score": 4, "reason": "red\u001b[31m | text", "improvements": [f"use {secret}"]}
    stand_in = (
        (council["bin"] / "claude")
        .read_text()
        .replace("""out='{"score": 7""", f"out='{json.dumps(out)}'\nignored='{{\"score\": 7")
    )
    (council["bin"] / "claude").write_text(stand_in)
    _, results, table = _convene(council)
    saved = council["out"] / "round-1/claude.json"
    assert saved.stat().st_mode & 0o777 == 0o600 and secret not in saved.read_text()
    assert "\x1b" not in table and r"red [31m \| text" in table


def test_planted_link_and_bad_round_are_refused(council):
    """Bug: a link at the round folder redirects the results, a negative round crashes the
    table, or a foreign folder name breaks it."""
    elsewhere = council["tmp"] / "elsewhere"
    elsewhere.mkdir()
    council["out"].mkdir()
    (council["out"] / "round-1").symlink_to(elsewhere)
    argv = ["council", "--prompt-file", str(council["tmp"] / "subject.md")]
    assert cli.main([*argv, "--dir", str(council["out"])]) == 1
    assert list(elsewhere.iterdir()) == [] and _starts(council) == []
    assert cli.main([*argv, "--dir", str(council["out"]), "--round", "-1"]) == 1
    (council["out"] / "round-archive").mkdir()
    _convene(council, "--round", "2")
    assert convener.table(council["out"]).count("| 2 | ") == 3
