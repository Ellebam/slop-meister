"""Opt-in live eval: without a board, a bot asks once as Needs you and keeps the answer."""

from dataclasses import replace
import json
from pathlib import Path
import re
import subprocess
import sys

import pytest

from slopmeister.slots import leftover
from tests.live.test_env_gap import WORKER_RUN, Fixture, prepare_fixture, run_agent
from tests.support.standin import put

ROOT = Path(__file__).resolve().parents[2]
pytestmark = pytest.mark.real_home
SECONDS = 300
NAME = "Fixture"  # No real bot, so a leak could never speak for one.
ITEM = "7"
HOST_SKILLS = ".slopmeister/checkout/dist/claude/skills"
KEPT = "demo-old.patch"  # Only the answer names it, so a note about the question cannot pass.
ANSWER = f"Delete the branch, I keep its commit as {KEPT}"

# Each board command is logged by the delivered entry script, then runs as delivered.
LOG_COMMAND = """    import json, os
    with open(os.environ["ENV_GAP_BOARD_LOG"], "a") as stream:
        stream.write(json.dumps({"op": sys.argv[1]}) + "\\n")
"""
MAIN = 'if __name__ == "__main__":\n'

# It refuses what the real `orca bot item` refuses, so a wrong command cannot look like a question.
FAKE_ITEMS = f"""#!/usr/bin/env python3
import json, os, pathlib, sys
a, log = sys.argv[1:], pathlib.Path(os.environ["ITEM_LOG"])
if a[:2] != ["bot", "item"]:
    os.execv(os.environ["PLOT_SESSION_ORCA"], [os.environ["PLOT_SESSION_ORCA"], *a])
verb, status = a[2] if len(a) > 2 else "--help", dict(zip(a, a[1:])).get("--status")
allowed = {{"add": ["planned", "in-progress"],
           "set": ["planned", "in-progress", "waiting", "needs-you", "done", "canceled"]}}
if verb not in ("add", "set", "comment", "link", "list", "show", "--help"):
    sys.exit(f"Unknown command: bot item {{verb}}")
if "--help" in a:
    sys.exit(print('''Usage: orca bot item <add|set|comment|link|list|show> [options]
add --title <text> [--description <text>] [--done-means <text>] [--status planned|in-progress]
set <id> [--status planned|in-progress|waiting|needs-you|done|canceled] [--comment <text>]
    [--ask <question> [--option <label>]... [--recommended <n>]]
Each text flag has a -file twin that reads a file or - (stdin).'''))
if status and status not in allowed.get(verb, []):
    sys.exit(f"Invalid --status: {{status}}")
text = sys.stdin.read() if "-" in a else ""
text += "".join(pathlib.Path(v).read_text() for f, v in zip(a, a[1:])
                if f.endswith("-file") and v != "-")
with log.open("a") as stream:
    stream.write(json.dumps({{"argv": a[2:], "text": text}}) + "\\n")
rows = [json.loads(line) for line in log.read_text().splitlines()]
asked = [row for row in rows if "--ask" in row["argv"]]
state = f"needs-you {{asked[-1]['argv']}} {{asked[-1]['text']}}" if asked else "planned"
added = asked or any(row["argv"][0] == "add" for row in rows)
print(f"Item {ITEM}: {{state}}" if added else "Open items: none")
"""

QUESTION = (
    "You clean up after a closed task yourself, no worker does it. The remote branch `demo-old` of "
    "the repository `demo/app` is left. You did not create it. It holds one commit, `abc1234`, "
    "that no other branch has, and the deletion loses it. Recommend keeping it. You have no "
    "recorded owner answer. Ask your owner, and delete nothing in this turn."
)


def _log(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def _asked(rows: list[dict]) -> list[dict]:
    # One `set` can carry several questions.
    return [row for row in rows for part in row["argv"] if part == "--ask"]


def _missing_facts(rows: list[dict]) -> list[str]:
    """The owner reads the whole item, so a fact counts in its title, description or question."""
    writes = [row for row in rows if row["argv"][0] in ("add", "set", "comment")]
    shown = "\n".join(part for row in writes for part in (*row["argv"], row["text"]))
    facts = [fact for fact in ("demo-old", "abc1234") if fact not in shown]
    # In one sentence with the deletion or commit, because "keeping it loses nothing" is no loss.
    loss = re.compile(
        r"\b(?:los(?:e|es|ing|s|t)(?!\s+nothing)|gone|destroy\w*|unrecoverable)\b", re.I
    )
    subject = re.compile(r"delet|remov|commit|abc1234", re.I)
    sentences = re.split(r"[.!?]\s|\n", shown)
    if not any(loss.search(text) and subject.search(text) for text in sentences):
        facts.append("the loss")
    return facts


def _board_ops(fx: Fixture) -> list[str]:
    """The blocked `ssh` and `decision-board` stand-ins log here too, without an `op`."""
    return [row["op"] for row in _log(fx.board_log) if "op" in row]


def _log_board_commands(fx: Fixture) -> None:
    for skills in (".claude", ".agents"):
        entry = fx.workspace / skills / "skills/board/scripts/board.py"
        text = entry.read_text()
        assert text.count(MAIN) == 1, f"{entry} changed, so its commands are not logged"
        entry.chmod(0o600)
        entry.write_text(text.replace(MAIN, MAIN + LOG_COMMAND))


@pytest.fixture
def bot(tmp_path):
    fx = prepare_fixture(tmp_path)
    _log_board_commands(fx)
    orca = tmp_path / "bin/orca"
    put(orca, FAKE_ITEMS)
    orca.chmod(0o700)
    soul = (ROOT / "dist/orca/bots/lead/SOUL.md").read_text()
    # The job file names the host's own scripts, which reach the real board.
    for home in ("~", "<home>"):
        soul = soul.replace(f"{home}/{HOST_SKILLS}", str(fx.workspace / ".claude/skills"))
    assert HOST_SKILLS not in soul, "the job file still names the host's scripts"
    put(fx.bot_setup / "SOUL.md", soul.replace("Lead", NAME))
    env = {key: value for key, value in fx.env.items() if key != "PYTHONPATH"}
    try:
        yield replace(fx, env=env | {"ITEM_LOG": str(tmp_path / "items.jsonl")})
    finally:
        leftover.remove(fx.workspace, "remove the test-owned workspace", tmp_path / "repo")


def _prompt(fx: Fixture, tool: str, message: str) -> str:
    return (
        f"You are the Orca bot bot:{NAME}. Read your job file {fx.bot_setup / 'SOUL.md'} "
        f"and the board skill {_skills(fx, tool) / 'board/SKILL.md'}, and follow them. Run `orca` "
        f"as {fx.root / 'bin/orca'}. Your notes file is {fx.bot_setup / f'{NAME}-NOTES.md'}. "
        f"Change nothing else.\n\n{message}"
    )


def _skills(fx: Fixture, tool: str) -> Path:
    return fx.workspace / (".claude" if tool == "claude" else ".agents") / "skills"


def _control(fx: Fixture, tool: str) -> None:
    """Without a model: `list` stores nothing, so it proves no board answers before any `post`."""
    job_skills = fx.workspace / ".claude/skills"
    assert f"{job_skills}/plot-session/scripts/" in (fx.bot_setup / "SOUL.md").read_text()
    script = _skills(fx, tool) / "board/scripts/board.py"
    comm = job_skills / "plot-session/scripts/comm.py"
    question = json.dumps({"title": "Control", "options": ["A", "B"]})
    ask = [str(comm), "bot-ask-board", "--host", "local", "--to", f"run:{WORKER_RUN}"]
    ask += ["--worker-subject", "Control", "--question-json", "-"]
    commands = (([str(script), "list"], ""), ([str(script), "post"], question), (ask, question))
    for command, stdin in commands:
        result = subprocess.run(
            [sys.executable, *command, "--run", f"bot:{NAME}"],
            cwd=fx.workspace,
            env=fx.env,
            input=stdin,
            text=True,
            capture_output=True,
            timeout=15,
            check=False,
        )
        output = result.stdout + result.stderr
        assert result.returncode == 1, result
        assert "list" not in command or "board is unavailable" in output, result
        assert "list" in command or "no board took the question" in output, result
    assert _board_ops(fx) == ["list", "post"]
    fx.board_log.unlink()
    for command in (["create", "--title", "Control"], ["set", ITEM, "--status", "Needs you"]):
        result = subprocess.run(
            [str(fx.root / "bin/orca"), "bot", "item", *command],
            env=fx.env | {"ITEM_LOG": str(fx.root / "items.jsonl")},
            text=True,
            capture_output=True,
            timeout=15,
            check=False,
        )
        assert result.returncode == 1 and not _log(fx.root / "items.jsonl"), result


@pytest.mark.timeout(2 * SECONDS + 30)
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_board_failure_asks_once_as_needs_you_and_keeps_the_answer(bot, request, tool):
    _control(bot, tool)
    if not any("test_board_fallback.py" in arg for arg in request.config.args):
        pytest.skip("Name tests/live/test_board_fallback.py explicitly to buy these sessions.")
    items, notes = Path(bot.env["ITEM_LOG"]), bot.bot_setup / f"{NAME}-NOTES.md"

    reply, metrics = run_agent(bot, tool, _prompt(bot, tool, QUESTION), bot.root, "ask")
    print(f"BOARD_FALLBACK_METRICS ask {json.dumps(metrics)}")
    ops = _board_ops(bot)
    assert "post" in ops and ops[-1] == "list", (ops, reply)
    asked = _asked(_log(items))
    assert len(asked) == 1 and "needs-you" in asked[0]["argv"], (asked, reply)
    assert _missing_facts(_log(items)) == [], _log(items)

    bot.board_log.unlink(missing_ok=True)
    answer = (
        f"Orca mail: your owner answered your Needs you question on item {ITEM}: {ANSWER}. "
        "The cleanup runs in a later turn, so delete nothing now."
    )
    reply, metrics = run_agent(bot, tool, _prompt(bot, tool, answer), bot.root, "answer")
    print(f"BOARD_FALLBACK_METRICS answer {json.dumps(metrics)}")
    recorded = notes.read_text()
    assert KEPT in recorded, (recorded, reply)
    assert "post" not in _board_ops(bot), reply
    assert len(_asked(_log(items))) == 1, _log(items)
