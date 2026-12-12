"""The launch line and the command file are the bytes the dispatcher and the tab rely on."""

from pathlib import Path
import shlex
import tomllib

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.launch import cli, command, workspace
from slopmeister.launch.model import INBOX_NOTICE, Launch
from slopmeister.launch.selection import select

WT = "/r/.worktrees/example-client-wt1"


def _launch(tmp_path: Path, tool: str, monkeypatch) -> Launch:
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setenv("HOME", "/h")
    monkeypatch.delenv("CODEX_HOME", raising=False)
    launch = Launch(
        "example-client", "example-client-wt1", "/r", tool=tool, claude_bin="/bin/claude"
    )
    launch.wt, launch.session_id = Path(WT), "sid"
    launch.unattended = True
    launch.model, launch.model_set = "o'k", True
    launch.extra = (
        ["--betas", "x(git *)"] if tool == "claude" else ["--config", 'notice="x(git *)"']
    )
    return launch


def test_claude_launch_line_golden(tmp_path, monkeypatch):
    """Bug: a variadic option swallows the kickoff, the config store override is lost, an
    ordinary launch starts in default mode and prompts a phone operator who cannot switch modes,
    or the session is not marked and its op run opens the desktop prompt."""
    launch = _launch(tmp_path, "claude", monkeypatch)
    kickoff = f"'{tmp_path}/example-client-wt1.md'"
    assert command.line(launch) == (
        f"cd '{WT}' && env -u CLAUDE_CONFIG_DIR -u ORCA_CLAUDE_INJECTED_CONFIG_DIR "
        "SLOPMEISTER_SECRET_BROKER=1 "
        f"SLOPMEISTER_SESSION_WORKSPACE='{WT}' TMPDIR='{WT}/.slopmeister-tmp' "
        "SLOPMEISTER_PROMPT_ROUTE='' '/bin/claude' "
        "--remote-control=example-client-wt1 -n example-client-wt1 "
        f"--session-id sid --strict-mcp-config --append-system-prompt-file '{WT}/CLAUDE.md' "
        f"--setting-sources user,project --settings '{WT}/.claude/access-settings.json' "
        "--model 'o'\\''k' '--betas' 'x(git *)' --dangerously-skip-permissions "
        f'-- "$(cat {kickoff})${{inbox_notice}}"'
    )


def test_claude_launch_line_carries_the_override_that_chose_its_store(tmp_path, monkeypatch):
    """Bug: the line dropped the override, so a start inside the worker read Orca's own pointer."""
    launch = _launch(tmp_path, "claude", monkeypatch)
    launch.claude_root, launch.claude_switched = Path("/acct"), True
    launch.claude_pointer = Path("/o v/selected-host")
    assert (
        "env CLAUDE_CONFIG_DIR='/acct' ORCA_CLAUDE_INJECTED_CONFIG_DIR='/acct' "
        "ORCA_CLAUDE_PROFILE_POINTER='/o v/selected-host' SLOPMEISTER_SECRET_BROKER=1 "
    ) in command.line(launch)


def test_codex_launch_line_golden(tmp_path, monkeypatch):
    """Bug: a worker inherits Orca's home or stops on approval menus and sandbox refusals."""
    launch = _launch(tmp_path, "codex", monkeypatch)
    launch.grants = ["--grant", "/v"]
    assert command.line(launch) == (
        f"cd '{WT}' && env CODEX_HOME='/h/.codex' SLOPMEISTER_SECRET_BROKER=1 "
        f"SLOPMEISTER_SESSION_WORKSPACE='{WT}' TMPDIR='{WT}/.slopmeister-tmp' "
        "SLOPMEISTER_PROMPT_ROUTE='' '/h/.local/bin/codex' --no-daemon "
        "--dangerously-bypass-approvals-and-sandbox "
        "--model 'o'\\''k' '--config' "
        "'notice=\"x(git *)\"' -c 'project_root_markers=[\"AGENTS.md\"]' "
        "-c 'project_doc_fallback_filenames=[]' -c 'project_doc_max_bytes=65536' "
        f"-C '{WT}' "
        f"-- \"$(cat '{tmp_path}/example-client-wt1.md')${{inbox_notice}}\""
    )


@pytest.mark.parametrize("service", [False, True])
def test_claude_plot_servers_join_strict_mcp(tmp_path, monkeypatch, service):
    """Bug: strict MCP hides a server the plot declares, or drops the service-action servers."""
    launch = _launch(tmp_path, "claude", monkeypatch)
    launch.wt = tmp_path / "workspace"
    files = [launch.wt / ".claude/plot-mcp.json"]
    if service:
        files.insert(0, launch.wt / ".claude/service-actions/mcp.json")
    for config in files:
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text('{"mcpServers":{}}')
    configs = " ".join(f"'{config}'" for config in files)
    assert f" --strict-mcp-config --mcp-config {configs} --append-system-prompt-file " in (
        command.line(launch)
    )


def test_codex_without_native_approval_bypasses_menus_and_sandbox(tmp_path, monkeypatch):
    """Bug: an ordinary Codex worker still stops on approval menus or sandbox refusals."""
    launch = _launch(tmp_path, "codex", monkeypatch)
    line = command.line(launch)
    assert " --no-daemon --dangerously-bypass-approvals-and-sandbox " in line
    assert "approval_policy" not in line and "sandbox" not in line.replace("-and-sandbox", "")


@pytest.mark.parametrize("redispatch", [False, True])
def test_failed_preparation_leaves_no_earlier_inbox(tmp_path, monkeypatch, redispatch):
    """Bug: a fresh launch of a reused name fails before its command file, and the redispatch
    that follows reads the mail of the earlier session."""
    launch = _launch(tmp_path, "claude", monkeypatch)
    launch.redispatch = redispatch
    launch.run_file.write_text("run_old\n")

    def fail(_: Launch) -> None:
        raise OSError("issue claim failed")

    monkeypatch.setattr(cli, "_prepare", fail)
    with pytest.raises(OSError, match="issue claim failed"):
        cli._launch(launch)
    assert launch.run_file.exists() is redispatch


@pytest.mark.parametrize("tool", ["claude", "codex"])
@pytest.mark.parametrize("redispatch", [False, True])
def test_command_file_execs_the_tool(tmp_path, monkeypatch, tool, redispatch):
    """Bug: the exec is lost and the terminal runs a login shell only, or a first launch whose
    pane never starts leaves the inbox of an earlier session of the same name for a redispatch."""
    launch = _launch(tmp_path, tool, monkeypatch)
    launch.line, launch.redispatch = f"cd '{WT}' && tool --flag && more", redispatch
    launch.run_file.write_text("run_old\n")
    command.write(launch)
    assert launch.run_file.exists() is redispatch
    mailbox, vault, tool_line = launch.command_file.read_text().splitlines()[1:]
    saved = f"'{WT}' '{tmp_path}/example-client-wt1.run'"
    assert mailbox.endswith(saved + (" 'adopt'" if redispatch else "") + ')"')
    assert vault == "unset SLOPMEISTER_VAULT"
    assert tool_line == f"cd '{WT}' && exec tool --flag && more"
    assert launch.command_file.stat().st_mode & 0o777 == 0o700


CLAUDE_EFFORT = " '--effort' 'high'"
CODEX_EFFORT = " '-c' 'model_reasoning_effort=\"high\"'"


@pytest.mark.parametrize(
    "tool,selection",
    [
        ("claude", (True, [], " --model 'o'\\''k'" + CLAUDE_EFFORT)),
        ("codex", (True, [], " --model 'o'\\''k'" + CODEX_EFFORT)),
        ("claude", (False, [], " '--model' 'claude-opus-5-5'" + CLAUDE_EFFORT)),
        ("codex", (False, [], " '--model' 'gpt-6.2-sol'" + CODEX_EFFORT)),
        ("claude", (False, ["--model", "requested"], CLAUDE_EFFORT + " '--model' 'requested'")),
        ("codex", (False, ["-mrequested"], CODEX_EFFORT + " '-mrequested'")),
        ("claude", (True, ["--effort=low"], " --model 'o'\\''k' '--effort=low'")),
        (
            "codex",
            (
                True,
                ["-cmodel_reasoning_effort=low"],
                " --model 'o'\\''k' '-cmodel_reasoning_effort=low'",
            ),
        ),
    ],
)
def test_native_argv(tmp_path, monkeypatch, tool, selection):
    """Bug: an omitted model or effort falls to the client's own default, or a default replaces
    or duplicates an explicit or native selector."""
    launch = _launch(tmp_path, tool, monkeypatch)
    launch.model_set, launch.extra, tail = selection
    select(launch)
    line = command.line(launch)
    anchor = "--settings '/r/.worktrees/example-client-wt1/.claude/access-settings.json'"
    if tool == "codex":
        anchor = "--no-daemon --dangerously-bypass-approvals-and-sandbox"
    assert anchor + tail + (" --dangerously-skip" if tool == "claude" else " -c ") in line


def test_codex_writer_pins_effective_native_approval(tmp_path, monkeypatch):
    """Bug: untrusted project config leaves a home MCP auto-approval setting effective."""
    launch = _launch(tmp_path, "codex", monkeypatch)
    launch.wt = tmp_path / "workspace"
    config = launch.wt / ".codex/config.toml"
    config.parent.mkdir(parents=True)
    config.write_text(
        '[mcp_servers.jira_write]\ncommand="/writer"\nargs=["--scope", "🐙"]\n'
        'required=true\n[mcp_servers.jira_write.tools.run]\napproval_mode="prompt"\n'
    )
    pins = [word for word in shlex.split(command.line(launch)) if word.startswith("mcp_servers.")]
    assert len(pins) == 1
    assert tomllib.loads(pins[0])["mcp_servers"] == tomllib.loads(config.read_text())["mcp_servers"]


def _orca(version: str, bound: bool, calls: list[tuple[str, ...]]):
    """Recorded Orca CLI results: 1.4.246 prints a concise view unless --full, 1.4.245 refuses
    --full and always prints the full record."""
    run = {"id": "run_fixture", "coordinator_handle": "term_fixture", "objective": "wt"}
    run["legacy"] = 0

    def fake(*args: str, checked: bool = False) -> dict:
        calls.append(args)
        if args[:2] == ("terminal", "list"):
            return {"truncated": False, "terminals": [{"handle": "term_fixture"}]}
        full = args[-1] == "--full"
        if full and version == "1.4.245":
            raise SlopmeisterError("invalid_argument")
        current = run if bound or args[1] == "run-create" else None
        if full or version == "1.4.245":
            return {"run": current}
        return {"runId": current and current["id"], "objective": "wt"}

    return fake


@pytest.mark.parametrize("version", ["1.4.246", "1.4.245"])
@pytest.mark.parametrize("bound", [False, True])
def test_inbox_binds_or_reuses_on_each_orca_release(monkeypatch, capsys, version, bound):
    """Bug: the concise 1.4.246 result lacks the binding's owner, so every session started
    without an inbox, or the older release refuses the flag that restores it."""
    calls: list[tuple[str, ...]] = []
    monkeypatch.setenv("ORCA_TERMINAL_HANDLE", "term_fixture")
    monkeypatch.setattr(command.terminal, "orca", _orca(version, bound, calls))
    assert command.initialize_mailbox(Path("/r/wt")) == ""
    assert "task inbox ready: run_fixture" in capsys.readouterr().err
    full = ("--full",) if version == "1.4.246" else ()
    lookup = ("orchestration", "run-current", "--from", "term_fixture")
    expected = [("terminal", "list"), (*lookup, "--full")]
    if version == "1.4.245":
        expected.append(lookup)
    if not bound:
        expected.append(
            ("orchestration", "run-create", "--from", "term_fixture", "--objective", "wt", *full)
        )
    assert calls == expected


def test_unknown_lookup_refusal_is_not_retried(monkeypatch, capsys):
    """Bug: any refusal is read as an old release and the lookup repeats on a broken runtime."""
    calls: list[tuple[str, ...]] = []

    def refused(*args: str, checked: bool = False) -> dict:
        calls.append(args)
        if args[:2] == ("terminal", "list"):
            return {"truncated": False, "terminals": [{"handle": "term_fixture"}]}
        raise SlopmeisterError("unavailable")

    monkeypatch.setenv("ORCA_TERMINAL_HANDLE", "term_fixture")
    monkeypatch.setattr(command.terminal, "orca", refused)
    assert command.initialize_mailbox(Path("/r/wt")) == INBOX_NOTICE
    assert "task inbox unavailable: unavailable" in capsys.readouterr().err
    assert len(calls) == 2


def _takeover(monkeypatch, adopted: object) -> list[tuple[str, ...]]:
    """An unbound new terminal, and Orca's answer when it resumes the saved Run."""
    calls: list[tuple[str, ...]] = []

    def fake(*args: str, checked: bool = False) -> dict:
        calls.append(args)
        if args[:2] == ("terminal", "list"):
            return {"truncated": False, "terminals": [{"handle": "term_fixture"}]}
        if args[1] == "run-current":
            return {"run": None}
        if args[1] == "run-use" and isinstance(adopted, SlopmeisterError):
            raise adopted
        owner = {"coordinator_handle": "term_fixture", "legacy": 0, "objective": "wt"}
        return {"run": {"id": "run_new", **owner} if args[1] == "run-create" else adopted}

    monkeypatch.setenv("ORCA_TERMINAL_HANDLE", "term_fixture")
    monkeypatch.setattr(command.terminal, "orca", fake)
    return calls


def test_redispatch_takes_over_the_saved_inbox(tmp_path, monkeypatch, capsys):
    """Bug: the replacement session creates a new Run, and mail that the dispatcher or a manager
    sends to the address of the replaced session is never read."""
    saved = tmp_path / "wt.run"
    saved.write_text("run_old\n")
    owner = {"coordinator_handle": "term_fixture", "legacy": 0, "objective": "wt"}
    calls = _takeover(monkeypatch, {"id": "run_old", **owner})
    assert command.initialize_mailbox(Path("/r/wt"), saved, adopt=True) == ""
    assert "task inbox ready: run_old" in capsys.readouterr().err
    use = ("orchestration", "run-use", "--id", "run_old", "--from", "term_fixture", "--full")
    assert calls[2:] == [use]
    assert saved.read_text() == "run_old\n"


@pytest.mark.parametrize(
    "case",
    [
        ("run_old\n", SlopmeisterError("timeout"), "timeout"),
        (
            "run_old\n",
            {"id": "run_old", "coordinator_handle": "term_fixture", "legacy": 0, "objective": "x"},
            "existing inbox belongs to another task",
        ),
        ("run_old --id run_other\n", None, "saved inbox identity is unreadable"),
    ],
)
def test_failed_takeover_creates_no_second_inbox(tmp_path, monkeypatch, capsys, case):
    """Bug: a fresh Run replaces a takeover that failed or whose outcome is unknown. Senders
    keep the old address, so the session must learn of the failure in its first prompt."""
    content, adopted, reason = case
    saved = tmp_path / "wt.run"
    saved.write_text(content)
    calls = _takeover(monkeypatch, adopted)
    assert command.initialize_mailbox(Path("/r/wt"), saved, adopt=True) == INBOX_NOTICE
    assert f"task inbox unavailable: {reason}" in capsys.readouterr().err
    assert not [call for call in calls if call[1] == "run-create"]
    assert saved.read_text() == content


@pytest.mark.parametrize("adopt", [False, True])
def test_launch_without_a_predecessor_inbox_creates_and_saves_one(tmp_path, monkeypatch, adopt):
    """Bug: a first launch takes over the inbox of an earlier session of the same name and reads
    its mail, or a redispatch of a session that predates the saved file starts without an inbox."""
    saved = tmp_path / "wt.run"
    if not adopt:
        saved.write_text("run_old\n")
    calls = _takeover(monkeypatch, None)
    assert command.initialize_mailbox(Path("/r/wt"), saved, adopt=adopt) == ""
    assert [call[1] for call in calls[2:]] == ["run-create"]
    assert saved.read_text() == "run_new\n"
    assert saved.stat().st_mode & 0o777 == 0o600


def test_fresh_launch_without_an_inbox_leaves_no_earlier_inbox_to_take_over(tmp_path, monkeypatch):
    """Bug: a first launch that gets no inbox keeps the file of an earlier session of the same
    name, and its later redispatch takes over that session's Run and reads its mail."""
    saved = tmp_path / "wt.run"
    saved.write_text("run_old\n")
    monkeypatch.delenv("ORCA_TERMINAL_HANDLE", raising=False)
    assert command.initialize_mailbox(Path("/r/wt"), saved) == INBOX_NOTICE
    assert not saved.exists()


def test_saved_inbox_is_never_read_or_written_through_a_link(tmp_path, monkeypatch):
    """Bug: a link in the state directory makes the launcher adopt a Run named by another file,
    or overwrite the file the link points to."""
    target, saved = tmp_path / "other", tmp_path / "wt.run"
    target.write_text("run_other\n")
    saved.symlink_to(target)
    calls = _takeover(monkeypatch, None)
    assert command.initialize_mailbox(Path("/r/wt"), saved, adopt=True) == INBOX_NOTICE
    assert calls == []
    assert command.initialize_mailbox(Path("/r/wt"), saved) == ""
    assert target.read_text() == "run_other\n"
    assert not saved.is_symlink()


@pytest.mark.parametrize("granted", [True, False])
def test_worker_receives_the_vault_this_launch_granted(tmp_path, monkeypatch, granted):
    """Bug: the worker reads the vault from Orca's environment, a relative selection or a link
    switched after the grant, so it searches a vault this launch did not grant."""
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    monkeypatch.chdir(tmp_path)
    launch = Launch("example-notes", "example-notes-one", "", tool="codex")
    launch.wt = tmp_path / launch.name
    launch.wt.mkdir()
    selected = tmp_path / "selected"
    selected.mkdir()
    Path("link").symlink_to("selected")
    if granted:
        monkeypatch.setenv("SLOPMEISTER_VAULT", "link")
    else:
        monkeypatch.delenv("SLOPMEISTER_VAULT", raising=False)
    workspace.grants(launch)
    Path("link").unlink()
    Path("link").symlink_to(launch.name)
    launch.line = f"cd '{launch.wt}' && env"
    command.write(launch)
    lines = launch.command_file.read_text().splitlines()
    expected = f"export SLOPMEISTER_VAULT='{selected.resolve()}'" if granted else None
    assert (expected or "unset SLOPMEISTER_VAULT") in lines


def test_attended_launch_asks_before_each_action(tmp_path, monkeypatch):
    """Bug: a plot without target.unattended starts its sessions in bypass mode."""
    claude = _launch(tmp_path, "claude", monkeypatch)
    claude.unattended = False
    assert " --permission-mode auto " in command.line(claude)
    codex = _launch(tmp_path, "codex", monkeypatch)
    codex.unattended = False
    line = command.line(codex)
    assert "--dangerously-bypass-approvals-and-sandbox" not in line
    assert 'approval_policy="on-request"' in line


def test_redispatch_replaces_an_inbox_that_orca_no_longer_has(tmp_path, monkeypatch):
    """Bug: after Orca lost the saved Run, every later redispatch started without an inbox."""
    saved = tmp_path / "wt.run"
    saved.write_text("run_old\n")
    calls = _takeover(monkeypatch, SlopmeisterError("run_not_found"))
    assert command.initialize_mailbox(Path("/r/wt"), saved, adopt=True) == ""
    assert [call[1] for call in calls[2:]] == ["run-use", "run-create"]
    assert saved.read_text() == "run_new\n"
