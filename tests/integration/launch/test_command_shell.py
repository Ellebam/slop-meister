"""The command file hands the native tool exactly the argv the launch asked for, through zsh."""

import json
from pathlib import Path
import re
import subprocess

import pytest

from slopmeister.launch.model import INBOX_NOTICE
from tests.integration.launch.helpers import (
    KICKOFF,
    Machine,
    executable,
    launch,
    machine,
    reported,
    target,
)

# Both tool cases use one process-visible session name. Keep them on the same worker.
pytestmark = pytest.mark.xdist_group("launch-command-shell")

MODEL = "future model's $(touch SHOULD-NOT-EXIST); `false` $HOME"
RECORDER = (
    "#!/usr/bin/env python3\nimport json, os, sys\n"
    "open(os.environ['MODEL_ARGS'], 'w').write(json.dumps(sys.argv[1:]))\n"
    "open(os.environ['MODEL_ARGS'] + '.workspace', 'w').write("
    "os.environ['SLOPMEISTER_SESSION_WORKSPACE'])\n"
    "open(os.environ['MODEL_ARGS'] + '.tmpdir', 'w').write(os.environ['TMPDIR'])\n"
)


def _unattended_world(tmp_path):
    """A plot starts in bypass mode only when it opts in, and these commands expect it."""
    world = machine(tmp_path)
    declaration = world.root / "plots/example-client/plot.toml"
    declaration.write_text(
        declaration.read_text().replace("[target]\n", "[target]\nunattended = true\n")
    )
    return world


def _claude(world: Machine, worktree: Path, recorded: list[str]) -> tuple[list[str], list[str]]:
    """The argv around the model and extra arguments; the session id is fresh per launch."""
    assert re.fullmatch(r"[a-f0-9-]{36}", recorded[4])
    before = [
        *(
            "--remote-control=example-client-argv-shell",
            "-n",
            "example-client-argv-shell",
            "--session-id",
            recorded[4],
        ),
        *("--strict-mcp-config", "--append-system-prompt-file", f"{worktree}/CLAUDE.md"),
        *("--setting-sources", "user,project"),
        *("--settings", f"{worktree}/.claude/access-settings.json"),
    ]
    return before, ["--dangerously-skip-permissions", "--", KICKOFF + INBOX_NOTICE]


def _codex(world: Machine, worktree: Path, recorded: list[str]) -> tuple[list[str], list[str]]:
    after = [
        *("-c", 'project_root_markers=["AGENTS.md"]', "-c", "project_doc_fallback_filenames=[]"),
        *("-c", "project_doc_max_bytes=65536"),
        *("-C", str(worktree), "--", f"{worktree.name}\n\n{KICKOFF}{INBOX_NOTICE}"),
    ]
    return ["--no-daemon", "--dangerously-bypass-approvals-and-sandbox"], after


CASES = [
    (
        "claude",
        "bin/claude",
        ["--effort", "low", "--betas", "x(echo --model x)"],
        _claude,
    ),
    (
        "codex",
        "home/.local/bin/codex",
        ["-c", 'model_reasoning_effort="low"', "--config", 'notice="--model x"'],
        _codex,
    ),
]


def _recorded(world: Machine, output: str) -> list[str]:
    record = world.root / "argv.json"
    command = reported(output, "command file")
    subprocess.run(["zsh", "-f", command], env={**world.env, "MODEL_ARGS": str(record)}, check=True)
    return json.loads(record.read_text())


@pytest.mark.parametrize(("tool", "binary", "extra", "native"), CASES)
def test_command_file_preserves_argv(tmp_path, tool, binary, extra, native):
    """Bug: zsh expands a quote, substitution or backtick in the model or a tool argument, or the
    argv is reordered so a variadic option swallows the kickoff."""
    world = _unattended_world(tmp_path)
    repo = target(tmp_path / "repo")
    executable(tmp_path / binary, RECORDER)
    result = launch(
        world,
        str(repo),
        "example-client",
        "example-client-argv-shell",
        "--tool",
        tool,
        "--model",
        MODEL,
        "--",
        *extra,
    )
    assert "model requested (prepared): " in result.stdout
    assert "model observed" not in result.stdout
    record = tmp_path / "argv.json"
    recorded = _recorded(world, result.stdout)
    assert Path(str(record) + ".workspace").read_text() == str(
        repo / ".worktrees/example-client-argv-shell"
    )
    assert Path(str(record) + ".tmpdir").read_text() == str(
        repo / ".worktrees/example-client-argv-shell/.slopmeister-tmp"
    )
    before, after = native(world, repo / ".worktrees/example-client-argv-shell", recorded)
    assert recorded == [*before, "--model", MODEL, *extra, *after]
    assert "model_context_window" not in recorded


@pytest.mark.parametrize(("tool", "binary", "extra", "native"), CASES)
def test_bare_redispatch_keeps_saved_model_and_effort(tmp_path, tool, binary, extra, native):
    """Bug: a redispatch without model or effort options gives the worker the defaults instead of
    its saved choice, or the saved line's quoting changes the model on the way back."""
    world = _unattended_world(tmp_path)
    repo = target(tmp_path / "repo")
    executable(tmp_path / binary, RECORDER)
    args = [str(repo), "example-client", "example-client-argv-shell", "--tool", tool]
    launch(world, *args, "--model", MODEL, "--", *extra)
    recorded = _recorded(world, launch(world, *args, "--redispatch").stdout)
    before, after = native(world, repo / ".worktrees/example-client-argv-shell", recorded)
    assert recorded == [*before, "--model", MODEL, *extra[:2], *after]
    assert not (repo / ".worktrees/example-client-argv-shell/SHOULD-NOT-EXIST").exists()


def test_unreadable_saved_command_names_its_file_and_yields_to_explicit_selectors(tmp_path):
    """Bug: a truncated saved command crashes a bare redispatch, or blocks the explicit retry."""
    world = _unattended_world(tmp_path)
    repo = target(tmp_path / "repo")
    args = [str(repo), "example-client", "example-client-saved", "--tool", "claude"]
    launch(world, *args)
    saved = tmp_path / "state/example-client-saved.command"
    saved.write_text("")
    refused = launch(world, *args, "--redispatch", ok=False)
    assert f"saved command has no kickoff separator: {saved}" in refused.stderr
    retried = launch(world, *args, "--redispatch", "--model", "chosen", "--", "--effort", "low")
    assert "--model 'chosen' '--effort' 'low'" in retried.stdout


def _assert_supported_models(world, repo, record, native):
    for index, model in enumerate(("gpt-5.6-sol", "gpt-6-astra")):
        name = f"example-client-context-{index}"
        result = launch(
            world, str(repo), "example-client", name, "--tool", "codex", "--model", model
        )
        command = reported(result.stdout, "command file")
        subprocess.run(
            ["zsh", "-f", command], env={**world.env, "MODEL_ARGS": str(record)}, check=True
        )
        supported = json.loads(record.read_text())
        before, after = native(world, repo / f".worktrees/{name}", supported)
        assert supported == [
            *before,
            "--model",
            model,
            "-c",
            'model_reasoning_effort="high"',
            *after,
        ]
        assert "model_context_window" not in supported


def test_redispatch_on_the_other_tool_runs_the_model_it_reports(tmp_path):
    """Bug: the launcher could not tell from its own saved line which tool the worker ran on, or
    the new worker got another model than the report names."""
    world = machine(tmp_path)
    for _tool, binary, *_rest in CASES:
        executable(tmp_path / binary, RECORDER)
    args = [str(target(tmp_path / "repo")), "example-client", "example-client-other-tool"]
    launch(world, *args, "--tool", "claude")
    steps = [("codex", "gpt-6.2-sol", "claude"), ("claude", "claude-opus-5-5", "codex")]
    for tool, model, earlier in steps:
        output = launch(world, *args, "--redispatch", "--tool", tool).stdout
        assert f'to "{model}", the replaced worker ran on {earlier}' in output
        recorded = _recorded(world, output)
        assert recorded[recorded.index("--model") + 1] == model
