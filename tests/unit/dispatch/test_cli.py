"""Dispatcher parsing preserves its optional name and model surface."""

import shlex
import subprocess

import pytest

from slopmeister.dispatch import cli, command
from slopmeister.errors import SlopmeisterError, UsageError


@pytest.mark.parametrize(
    ("argv", "expected"),
    [
        ([], command.Settings("claude", "", "")),
        (["codex"], command.Settings("codex", "", "")),
        (["claude", "phone"], command.Settings("claude", "phone", "")),
        (
            ["codex", "phone", "--model", "gpt-5"],
            command.Settings("codex", "phone", "gpt-5"),
        ),
    ],
)
def test_optional_name_and_model_keep_the_old_argument_order(argv, expected):
    """Bug: adding Python parsing made the formerly valid unnamed form fail."""
    assert cli.parse(argv) == expected


@pytest.mark.parametrize(
    "argv",
    [
        ["other"],
        ["claude", "Bad"],
        ["claude", "bad/name"],
        ["claude", "has space"],
        ["claude", "--unknown"],
        ["claude", "phone", "extra"],
        ["claude", "phone", "--model"],
        ["claude", "phone", "--model", "one", "--model", "two"],
        ["--model", "one"],
        ["claude", "--model=one"],
    ],
)
def test_invalid_dispatch_arguments_are_refused(argv):
    """Bug: an option or hostile name was treated as state-bearing input."""
    with pytest.raises(UsageError):
        cli.parse(argv)


@pytest.mark.parametrize("model", ["", "-danger"])
def test_empty_or_option_shaped_model_is_refused(model):
    """Bug: the model value could inject a native option or silently disappear."""
    with pytest.raises(SlopmeisterError):
        cli.parse(["claude", "phone", "--model", model])


def test_launch_line_quotes_workspace_arguments_and_kickoff(tmp_path):
    """Bug: spaces or quotes changed the same-tab command seen by the tool."""
    line = command.line(tmp_path / "work tree", ["tool", "a'b"], tmp_path / "kick off")
    assert "cd '" in line and "'a'\\''b'" in line
    assert ' -- "$(cat ' in line and "kick off" in line


def test_dispatchers_keep_the_native_approval_boundary(tmp_path, monkeypatch):
    """Bug: a dispatcher inherits permissive approval settings unlike its worker."""
    executable = tmp_path / ".local/bin/codex"
    executable.parent.mkdir(parents=True)
    executable.write_text("#!/bin/sh\nexit 0\n")
    executable.chmod(0o755)
    monkeypatch.setattr(command.Path, "home", lambda: tmp_path)
    monkeypatch.setattr(command.shutil, "which", lambda _name: "/bin/claude")
    codex = command.prefix(command.Settings("codex", "", ""), tmp_path / "workspace")
    claude = command.prefix(command.Settings("claude", "", ""), tmp_path / "workspace")
    pins = [codex[index + 1] for index, value in enumerate(codex[:-1]) if value == "-c"]
    assert pins.count('approval_policy="on-request"') == 1
    assert pins.count('approvals_reviewer="auto_review"') == 1
    assert "--dangerously-bypass-approvals-and-sandbox" not in codex
    assert "--dangerously-skip-permissions" not in claude
    assert claude[claude.index("--permission-mode") + 1] == "auto"


def _guard(monkeypatch, path) -> None:
    monkeypatch.setattr(command, "sleep_guard", lambda: (str(path), "-i"))


def test_only_no_launch_fixture_may_skip_the_sleep_guard(tmp_path, monkeypatch):
    """Bug: portable dispatch fixtures required a system executable they never run."""
    _guard(monkeypatch, tmp_path / "missing")
    monkeypatch.delenv("DISPATCH_NO_LAUNCH", raising=False)
    with pytest.raises(SlopmeisterError, match="sleep guard not found"):
        cli.main(["claude"])
    monkeypatch.setenv("DISPATCH_NO_LAUNCH", "1")
    monkeypatch.setattr(
        cli,
        "_prepare",
        lambda settings: (tmp_path, tmp_path / "kickoff", "text", ["tool"], {}),
    )
    assert cli.main(["claude"]) == 0


def test_codex_launch_reaches_execute_without_daemon_preflight(tmp_path, monkeypatch):
    """Bug: a standalone dispatcher is still blocked by the shared daemon's preflight."""
    executable = tmp_path / "guard"
    executable.write_text("")
    executable.chmod(0o755)
    _guard(monkeypatch, executable)
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "codex"))
    monkeypatch.delenv("DISPATCH_NO_LAUNCH", raising=False)
    monkeypatch.setattr(
        cli,
        "_prepare",
        lambda settings: (tmp_path, tmp_path / "kickoff", "text", ["tool"], {}),
    )
    called = []
    monkeypatch.setattr(cli.command, "execute", lambda *args: called.append(args))
    assert cli.main(["codex"]) == 0
    assert called == [(tmp_path, ["tool"], "text")]


@pytest.mark.parametrize(
    ("argument", "name"), [("phone-claude", "phone-claude"), ("--host-name", "mac-claude")]
)
def test_open_uses_orca_without_preparing_in_the_callers_session(
    tmp_path, monkeypatch, capsys, argument, name
):
    """Bug: phone bootstrap replaced its own Claude session with the dispatcher."""
    from types import SimpleNamespace

    runnable = tmp_path / "guard"
    runnable.write_text("")
    runnable.chmod(0o755)
    _guard(monkeypatch, runnable)
    host_file = tmp_path / ".config/slopmeister/host"
    host_file.parent.mkdir(parents=True)
    host_file.write_text("mac\n")
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setattr(cli, "_process_exists", lambda pattern: False)
    monkeypatch.setattr(cli, "_prepare", lambda settings: pytest.fail("prepared in caller"))
    calls = []
    monkeypatch.setattr(
        cli,
        "terminal",
        SimpleNamespace(
            ready=lambda: True,
            register=lambda repo: calls.append(("register", repo)),
            create=lambda *args: calls.append(("create", args)) or "term_fixture",
        ),
        raising=False,
    )
    assert cli.main(["--open", "claude", argument]) == 0
    assert [name for name, _ in calls] == ["register", "create"]
    assert calls[1][1][1] == f"{name} dispatcher" and name in calls[1][1][2]
    assert "term_fixture" in capsys.readouterr().out


def test_open_stops_when_orca_is_unreachable(monkeypatch, capsys):
    """Bug: an unreachable Orca printed a command for a person to paste into another terminal."""
    from types import SimpleNamespace

    monkeypatch.setattr(
        cli,
        "terminal",
        SimpleNamespace(ready=lambda: False, register=lambda repo: pytest.fail("registered")),
    )
    with pytest.raises(SlopmeisterError, match="Orca is unreachable") as stopped:
        cli._open(command.Settings("claude", "phone-claude", ""))
    assert "workstation skill" in str(stopped.value)
    assert "task' 'dispatch'" not in str(stopped.value) + capsys.readouterr().out


def test_open_without_a_terminal_handle_requires_inspection(monkeypatch, capsys):
    """Bug: an unconfirmed terminal create printed a rerun line and started two dispatchers."""
    from types import SimpleNamespace

    monkeypatch.setattr(
        cli,
        "terminal",
        SimpleNamespace(ready=lambda: True, register=lambda repo: None, create=lambda *args: None),
    )
    with pytest.raises(SlopmeisterError, match="unconfirmed"):
        cli._open(command.Settings("claude", "phone-claude", ""))
    assert "run this" not in capsys.readouterr().out


def test_open_preserves_inspection_advice_for_a_real_create_refusal(monkeypatch):
    calls = []

    def run(args, **_):
        calls.append(args)
        return subprocess.CompletedProcess(
            args, 1, '{"ok":false,"error":{"code":"selector_not_found"}}', ""
        )

    monkeypatch.setattr(cli.terminal, "ready", lambda: True)
    monkeypatch.setattr(cli.terminal, "register", lambda _: None)
    monkeypatch.setattr(cli.terminal.subprocess, "run", run)
    with pytest.raises(SlopmeisterError) as stopped:
        cli._open(command.Settings("claude", "phone-claude", ""))
    assert str(stopped.value) == (
        "Orca terminal creation is unconfirmed, inspect Orca before retrying"
    )
    assert len(calls) == 1 and calls[0][1:3] == ["terminal", "create"]


def test_open_name_collision_refuses_before_orca_start(tmp_path, monkeypatch):
    """Bug: a second phone request opened an Orca tab before detecting the live dispatcher."""
    from types import SimpleNamespace

    runnable = tmp_path / "guard"
    runnable.write_text("")
    runnable.chmod(0o755)
    _guard(monkeypatch, runnable)
    monkeypatch.setattr(cli, "_process_exists", lambda pattern: True)
    monkeypatch.setattr(
        cli,
        "terminal",
        SimpleNamespace(ready=lambda: pytest.fail("Orca was started")),
    )
    with pytest.raises(SlopmeisterError, match="already carries dispatcher name"):
        cli.main(["--open", "claude", "phone-claude"])


def test_open_codex_pins_normal_home_in_terminal(tmp_path, monkeypatch):
    """Bug: Orca's own CODEX_HOME sent the opened dispatcher to the wrong trust and daemon store."""
    from pathlib import Path
    from types import SimpleNamespace

    foreign = tmp_path / "orca-codex-home"
    monkeypatch.setenv("CODEX_HOME", str(foreign))
    created = []
    monkeypatch.setattr(
        cli,
        "terminal",
        SimpleNamespace(
            ready=lambda: True,
            register=lambda repo: None,
            create=lambda *args: created.append(args[-1]) or "term_codex",
        ),
    )
    settings = command.Settings("codex", "phone-codex", "")
    assert cli._open(settings) == 0
    normal = f"CODEX_HOME={Path.home() / '.codex'}"
    assert normal in created[0] and str(foreign) not in created[0]


def test_dispatcher_starts_on_the_account_selected_in_orca(tmp_path, monkeypatch):
    """Bug: the dispatcher's exec bypasses Orca's function and its workers ignore later switches."""
    home = tmp_path / "account/home"
    home.mkdir(parents=True)
    pointer = tmp_path / "selected-host"
    pointer.write_text(f"{home}\n")
    monkeypatch.setenv("ORCA_CLAUDE_PROFILE_POINTER", str(pointer))
    store, env = cli._trust("claude", tmp_path / "workspace")
    assert store == home / ".claude.json"
    for source in (env, cli.os.environ):
        assert source["CLAUDE_CONFIG_DIR"] == source["ORCA_CLAUDE_INJECTED_CONFIG_DIR"] == str(home)

    pointer.write_text("")
    monkeypatch.setattr(cli.Path, "home", lambda: tmp_path)
    store, env = cli._trust("claude", tmp_path / "workspace")
    assert store == tmp_path / ".claude.json"
    # The exec passes os.environ, so the previous account's keys must be gone from it as well.
    for source in (env, cli.os.environ):
        assert not {"CLAUDE_CONFIG_DIR", "ORCA_CLAUDE_INJECTED_CONFIG_DIR"} & set(source)


def test_dispatcher_keeps_the_operators_own_store(tmp_path, monkeypatch):
    """Bug: an operator-set store is marked as Orca's choice and the next switch replaces it."""
    monkeypatch.setenv("CLAUDE_CONFIG_DIR", "own")
    store, env = cli._trust("claude", tmp_path)
    assert store == (tmp_path / "own").resolve() / ".claude.json"
    assert env["CLAUDE_CONFIG_DIR"] == str((tmp_path / "own").resolve())
    assert "ORCA_CLAUDE_INJECTED_CONFIG_DIR" not in env


def test_dispatcher_runs_with_the_absolute_vault_it_granted(tmp_path, monkeypatch):
    """Bug: a relative or linked vault is granted, then lost when the dispatcher moves."""
    monkeypatch.chdir(tmp_path)
    (tmp_path / "selected").mkdir()
    (tmp_path / "link").symlink_to("selected")
    monkeypatch.setenv("SLOPMEISTER_VAULT", "link")
    monkeypatch.setenv("DISPATCH_STATE_DIR", str(tmp_path / "state"))
    installed = []
    monkeypatch.setattr(cli, "_trust", lambda tool, workspace: (tmp_path / "store", {}))
    monkeypatch.setattr(cli, "_install", lambda tool, trust, roots: installed.append(roots[1]))
    monkeypatch.setattr(cli, "_kickoff", lambda *args: "text")
    monkeypatch.setattr(cli.command, "prefix", lambda settings, workspace: ["tool"])
    env = cli._prepare(command.Settings("claude", "vault", ""))[4]
    assert installed == [(tmp_path / "selected").resolve()]
    assert env["SLOPMEISTER_VAULT"] == str((tmp_path / "selected").resolve())


@pytest.mark.parametrize("granted", [True, False])
def test_printed_dispatch_line_keeps_the_prepared_vault(tmp_path, monkeypatch, capsys, granted):
    """Bug: the printed launch line, run in another terminal, takes that terminal's vault."""
    workspace, kickoff = tmp_path / "workspace", tmp_path / "kickoff.md"
    workspace.mkdir()
    kickoff.write_text("text")
    selected = tmp_path / "selected"
    env = {"SLOPMEISTER_VAULT": str(selected)} if granted else {}
    prepared = (workspace, kickoff, "text", ["printenv", "SLOPMEISTER_VAULT"], env)
    monkeypatch.setattr(cli, "_prepare", lambda settings: prepared)
    monkeypatch.setenv("DISPATCH_NO_LAUNCH", "1")
    assert cli.main(["claude", ""]) == 0
    printed = capsys.readouterr().out.splitlines()
    line = next(row for row in printed if " && exec " in row)
    words = shlex.split(line.partition(" && exec ")[2])
    start = words.index("env") + 1
    chosen = [f"SLOPMEISTER_VAULT={selected}"] if granted else ["-u", "SLOPMEISTER_VAULT"]
    assert words[start : start + len(chosen)] == chosen


@pytest.mark.parametrize("selection", ["selected", "none", "missing"])
def test_open_carries_the_callers_vault_into_orca(tmp_path, monkeypatch, selection):
    """Bug: the opened dispatcher takes its vault from Orca, not from the caller's choice."""
    from types import SimpleNamespace

    monkeypatch.setattr(cli.Path, "home", lambda: tmp_path)
    monkeypatch.chdir(tmp_path)
    (tmp_path / "selected").mkdir()
    if selection == "none":
        monkeypatch.delenv("SLOPMEISTER_VAULT", raising=False)
    else:
        monkeypatch.setenv("SLOPMEISTER_VAULT", selection)
    created = []
    monkeypatch.setattr(
        cli,
        "terminal",
        SimpleNamespace(
            ready=lambda: True,
            register=lambda repo: None,
            create=lambda *args: created.append(args[-1]) or "term_vault",
        ),
    )
    settings = command.Settings("codex", "phone-codex", "")
    if selection == "missing":
        with pytest.raises(SlopmeisterError, match="vault not found"):
            cli._open(settings)
        assert created == []
        return
    assert cli._open(settings) == 0
    line = shlex.split(created[0])[2]
    words = shlex.split(line.partition(" && ")[2])
    chosen = (
        [f"SLOPMEISTER_VAULT={(tmp_path / 'selected').resolve()}"]
        if selection == "selected"
        else ["-u", "SLOPMEISTER_VAULT"]
    )
    assert words[: 1 + len(chosen)] == ["env", *chosen]


def test_codex_dispatcher_pins_approval_policy_and_reviewer(tmp_path, monkeypatch):
    """Bug: a dispatcher inherits permissive approval settings unlike its worker."""
    executable = tmp_path / ".local/bin/codex"
    executable.parent.mkdir(parents=True)
    executable.write_text("#!/bin/sh\nexit 0\n")
    executable.chmod(0o755)
    monkeypatch.setattr(command.Path, "home", lambda: tmp_path)
    args = command.prefix(command.Settings("codex", "", ""), tmp_path / "workspace")
    pins = [args[index + 1] for index, value in enumerate(args[:-1]) if value == "-c"]
    assert pins.count('approval_policy="on-request"') == 1
    assert pins.count('approvals_reviewer="auto_review"') == 1
