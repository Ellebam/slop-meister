"""No launch starts on a model that its tool cannot run, and one host file replaces a model or
pauses a tool until a stated time."""

from datetime import UTC, datetime, timedelta
import json
from pathlib import Path
import re

import pytest

from slopmeister.launch import arguments, command, override, tier
from slopmeister.launch.model import Launch, Stop
from slopmeister.launch.selection import select

OPUS, SONNET, HAIKU = "claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"
SOL, TERRA = "gpt-6.2-sol", "gpt-6.1-terra"
CLAUDE_LINE = "cd /w && exec env -u CLAUDE_CONFIG_DIR claude {} --dangerously-skip-permissions -- k"
CODEX_LINE = "cd /w && exec env CODEX_HOME=/h/.codex codex --no-daemon {} -C /w -- k"
LATER, EARLIER = "2999-01-01T00:00:00+01:00", "2020-01-01T00:00:00+01:00"


@pytest.fixture(autouse=True)
def state(monkeypatch, tmp_path):
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))


def _file(text: str) -> None:
    path = Path.home() / override.FILE
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def _entry(key: str, model: str, until: str = LATER, effort: str = "high") -> str:
    return f'[{key}]\nmodel = "{model}"\neffort = "{effort}"\nuntil = {until}\n'


def _launch(*options: str) -> Launch:
    launch = arguments.parse(["/r", "slopmeister", "slopmeister-1-x", *options])
    launch.light_allowed = True
    arguments.check_model(launch)
    override.admit(launch)
    tier.apply(launch)
    select(launch)
    return launch


def _tail(*options: str) -> str:
    return command._tail(_launch(*options)).replace("'", "").strip()


def _replaced(line: str, options: str, record: dict | None = None) -> None:
    """The saved files of the worker that a redispatch replaces."""
    launch = arguments.parse(["/r", "slopmeister", "slopmeister-1-x"])
    launch.command_file.write_text("#!/bin/zsh -l\n" + line.format(options) + "\n")
    if record:
        launch.tier_file.write_text(json.dumps(record))


CLAUDE_EFFORT, CODEX_EFFORT = "--effort high", '-c model_reasoning_effort="high"'
ASTRA, FABLE = "gpt-6.2-astra", "claude-fable-5-2"


@pytest.mark.parametrize(
    ("options", "asked", "tail"),
    [
        (["--tool", "codex", "--model", OPUS], OPUS, f"--model {SOL} {CODEX_EFFORT}"),
        (["--tool", "codex", "--", "-m", SONNET], SONNET, f"--model {TERRA} {CODEX_EFFORT}"),
        (["--tool", "codex", "--", f"-m={FABLE}"], FABLE, f"--model {ASTRA} {CODEX_EFFORT}"),
        (
            ["--tool", "codex", "--", "-m", SOL, "--search", "-c", f'model="{HAIKU}"'],
            HAIKU,
            f"--model {SOL} {CODEX_EFFORT} --search",
        ),
        (["--", f"--model={TERRA}", "--effort", "low"], TERRA, f"--model {SONNET} --effort low"),
        (["--tool", "agy", "--model", SONNET], SONNET, "--model gemini-4-neon-high"),
        (["--redispatch", "--model", SOL], SOL, f"--model {OPUS} {CLAUDE_EFFORT}"),
    ],
)
def test_model_of_another_tool_gives_way(capsys, options, asked, tail):
    """Bug: a worker started on a model that its tool cannot run and ended at once, or the line
    named another model than the launch command."""
    assert _tail(*options) == tail
    used = tail.split()[1]
    shown = capsys.readouterr().out
    assert f'model changed from "{asked}" to "{used}", ' in shown
    assert f"cannot run a model of {'codex' if 'gpt' in asked else 'claude'} (from " in shown


@pytest.mark.parametrize(
    "options",
    [
        ["--model", HAIKU],
        ["--model", "opus"],
        ["--tool", "codex", "--model", "custom-model"],
        ["--tool", "opencode", "--model", OPUS],
    ],
)
def test_other_names_start_unchanged(capsys, options):
    """Bug: the launcher replaced a model the tool runs, an alias or a model of OpenCode."""
    launch = _launch(*options)
    assert (launch.model, launch.model_set) == (options[-1], True)
    line = f'plot-session: model "{options[-1]}" (from the command line)\n'
    assert capsys.readouterr().out == ("" if launch.tool == "opencode" else line)


@pytest.mark.parametrize(
    ("line", "saved", "options", "expected"),
    [
        (CLAUDE_LINE, f"--model {OPUS} --effort low", ["--tool", "codex"], SOL),
        (CLAUDE_LINE, f"--model {SONNET} --effort low", ["--tool", "codex"], TERRA),
        (CODEX_LINE, f"--model {SOL}", [], OPUS),
        (CODEX_LINE, f"-m {TERRA} -c 'model_reasoning_effort=\"low\"'", [], SONNET),
        (CODEX_LINE, f"-c 'model=\"{TERRA}\"'", [], SONNET),
        (CODEX_LINE, "--model unknown", [], OPUS),
    ],
)
def test_tool_change_starts_on_the_new_tools_model(capsys, line, saved, options, expected):
    """Bug: a redispatch on the other tool kept the model or the effort of the first tool."""
    _replaced(line, saved)
    effort = CODEX_EFFORT if options else CLAUDE_EFFORT
    assert _tail("--redispatch", *options) == f"--model {expected} {effort}"
    ran = "codex" if line == CODEX_LINE else "claude"
    why = f"the replaced worker ran on {ran} (from {override.MAP})"
    assert f' to "{expected}", {why}\n' in capsys.readouterr().out


def test_tool_change_with_a_named_model_drops_the_saved_effort():
    """Bug: Codex got the --effort option of the Claude worker that it replaced."""
    _replaced(CLAUDE_LINE, f"--model {OPUS} --effort low")
    tail = _tail("--redispatch", "--tool", "codex", "--model", ASTRA)
    assert tail == f"--model {ASTRA} {CODEX_EFFORT}"


def test_saved_choice_that_fits_stays(capsys):
    """Bug: a redispatch on the same tool lost the saved model or effort."""
    _replaced(CODEX_LINE, f"-m {TERRA} -c model_reasoning_effort=low")
    assert (
        _tail("--redispatch", "--tool", "codex") == f"--model {TERRA} -c model_reasoning_effort=low"
    )
    assert f'plot-session: model "{TERRA}" (from the saved command)\n' in capsys.readouterr().out


@pytest.mark.parametrize("asked", [[], ["--model", OPUS], ["--", "--model", OPUS]])
@pytest.mark.parametrize("redispatch", [[], ["--redispatch"]])
def test_replaced_model_gives_way(capsys, redispatch, asked):
    """Bug: a worker started on the replaced model, because its bot, its recovery command or its
    saved line names it."""
    _file(_entry("default.claude", SONNET, effort="medium"))
    _replaced(CLAUDE_LINE, f"--model {OPUS} --effort high")
    assert _tail(*redispatch, *asked) == f"--model {SONNET} --effort medium"
    if redispatch or asked:
        why = f"an override replaces it (from ~/{override.FILE}, until {LATER})"
        shown = capsys.readouterr().out
        assert f'model changed from "{OPUS}" to "{SONNET}", {why}\n' in shown


def test_only_a_redispatch_keeps_the_saved_choice():
    """Bug: a new worker took the model of an old one with its name, or a redispatch that names
    only an effort lost the saved model."""
    _replaced(CLAUDE_LINE, f"--model {SONNET} --effort low")
    assert _tail() == f"--model {OPUS} --effort high"
    assert _tail("--redispatch", "--", "--effort", "max") == f"--model {SONNET} --effort max"


def test_tool_change_keeps_the_light_tier():
    """Bug: a light worker came back on the default model of the other tool, because an override
    had changed the light model or gave the default tier the same one."""
    _file(_entry("light.claude", HAIKU))
    _replaced(CLAUDE_LINE, f"--model {HAIKU}")
    assert _launch("--redispatch", "--tool", "codex").model == TERRA
    _file(_entry("default.claude", SONNET))
    _replaced(CLAUDE_LINE, f"--model {SONNET}", {"tier": "light", "model": SONNET})
    assert _launch("--redispatch", "--tool", "codex").model == TERRA


def test_tier_record_decides_between_two_tiers_with_one_model():
    """Bug: while default and light share a model, or after that, a default worker that changed
    its tool came back on the light model."""
    record = {"tier": "default", "kind": "hard", "reason": "why", "model": OPUS, "branches": ["b"]}
    _file(_entry("default.claude", SONNET))
    _replaced(CLAUDE_LINE, f"--model {OPUS}", record)
    moved = _launch("--redispatch")
    tier.save(moved)
    assert tier.record(moved) == record | {"model": SONNET}
    (Path.home() / override.FILE).unlink()
    _replaced(CLAUDE_LINE, f"--model {SONNET}")
    assert _launch("--redispatch", "--tool", "codex").model == SOL


@pytest.mark.parametrize("replaces", [False, True])
def test_ended_override_leaves_the_worker_its_tier(replaces):
    """Bug: a default worker that an override had started on the light model came back on the
    light model of the other tool after the override ended."""
    _file(_entry("default.claude", SONNET))
    if replaces:
        _replaced(CLAUDE_LINE, f"--model {OPUS}")
    first = _launch(*["--redispatch"] * replaces)
    tier.save(first)
    saved = {"tier": "default", "kind": "", "reason": "", "model": SONNET}
    assert json.loads(first.tier_file.read_text()) == saved | {"branches": [first.name]}
    _replaced(CLAUDE_LINE, command._tail(first))
    (Path.home() / override.FILE).unlink()
    assert _launch("--redispatch", "--tool", "codex").model == SOL


@pytest.mark.parametrize(
    ("first", "last", "used"), [(OPUS, TERRA, TERRA), (TERRA, OPUS, SOL), (SOL, TERRA, TERRA)]
)
def test_several_model_options_become_one(capsys, first, last, used):
    """Bug: Codex refuses a second model option, so the worker ended at once."""
    tail = _tail("--tool", "codex", "--", "--model", first, "-c", f'model="{last}"', "--search")
    assert tail == f"--model {used} {CODEX_EFFORT} --search"
    assert re.search(f'(model|to) "{used}"', capsys.readouterr().out)


def test_override_that_ends_during_the_launch_is_over_for_all_of_it(capsys):
    """Bug: an override ended while the launch read its kickoff, and the report named another
    model than the command."""
    _file(_entry("default.claude", SONNET, effort="low"))
    launch = arguments.parse(["/r", "slopmeister", "slopmeister-1-x", "--kind", "hard"])
    override.admit(launch)
    tier.apply(launch)
    _file(_entry("default.claude", SONNET, EARLIER, "low"))
    select(launch)
    assert command._tail(launch).replace("'", "") == f" --model {OPUS} --effort high"
    assert f'model "{OPUS}" (from {override.MAP})\n' in capsys.readouterr().out


@pytest.mark.parametrize("options", [[], ["--kind", "hard"]])
def test_override_works_until_its_time(capsys, options):
    """Bug: the override did not reach a launch, outlived its time or hid where a model is from."""
    _file(_entry("default.claude", SONNET, effort="low"))
    assert _tail(*options) == f"--model {SONNET} --effort low"
    assert f'model "{SONNET}" (from ~/{override.FILE}, until {LATER})\n' in capsys.readouterr().out
    _file(_entry("default.claude", SONNET, EARLIER, "low"))
    assert _tail(*options) == f"--model {OPUS} --effort high"
    assert f'model "{OPUS}" (from {override.MAP})\n' in capsys.readouterr().out


def test_end_time_is_an_instant_and_excluded():
    """Bug: an entry with another offset ended hours off, or still worked at its end time."""
    _file(_entry("default.claude", SONNET, "2026-12-14T23:00:00+01:00"))
    end = datetime(2026, 12, 14, 22, tzinfo=UTC)
    assert override.load(end - timedelta(seconds=1)).pick("claude", "default")[0] == SONNET
    assert override.load(end).pick("claude", "default")[0] == OPUS


def test_paused_tool_refuses_with_its_reason():
    """Bug: a launch or a redispatch used a tool that the operator paused."""
    pause = '[pause.codex]\nreason = "weekly limit"\nuntil = '
    _file(pause + LATER)
    for options in ([], ["--redispatch"]):
        said = re.escape(f'codex is paused until {LATER}, reason "weekly limit", see ~/')
        with pytest.raises(Stop, match=said):
            _launch("--tool", "codex", *options)
    assert _launch().extra[1] == OPUS
    _file(pause + EARLIER)
    assert _launch("--tool", "codex").extra[1] == SOL


@pytest.mark.parametrize(
    ("text", "named"),
    [
        ("[default.claude\n", "line 1"),
        (f'[default.claude]\nmodel = "{SONNET}"\neffort = "high"\n', "default.claude.*until"),
        (_entry("default.claude", SONNET, "2026-12-14T23:00:00"), "default.claude.*offset"),
        (_entry("default.claude", SONNET, "2026-12-14"), "default.claude.*offset"),
        (_entry("default.claude", " "), "default.claude.*model"),
        (_entry("default.claude", SOL), f'default.claude.*"{SOL}" does not fit'),
        (_entry("defualt.claude", SONNET), "defualt.claude"),
        (_entry("light.agy", "gemini"), "light.agy"),
        (f"[pause.gemini]\nreason = 'x'\nuntil = {LATER}\n", "pause.gemini"),
        (f"default = 1\nuntil = {LATER}\n", "default.* is unknown"),
    ],
)
def test_broken_file_refuses_and_names_what_to_fix(text, named):
    """Bug: a typing error in the file silently brought back the paused model or tool."""
    _file(text)
    with pytest.raises(Stop) as stopped:
        _launch()
    assert stopped.match(f"(?s)models.toml.*{named}")


def test_abandon_and_opencode_ignore_a_broken_file():
    """Bug: a worker could not be abandoned, or OpenCode, which no entry can name, was refused."""
    _file("[")
    launch = arguments.parse(["/r", "slopmeister", "slopmeister-1-x"])
    launch.abandon = True
    override.admit(launch)
    select(launch)
    assert launch.extra == []
    assert _launch("--tool", "opencode").extra == []
