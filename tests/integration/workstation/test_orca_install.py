"""The public workstation command sets Orca through a stand-in runtime and a scratch profile."""

import json

import pytest

from slopmeister.workstation import install, orca
from tests.support.fakes import fake_binary
from tests.support.orca_runtime import TOKEN, Runtime, profile
from tests.support.workstation import ORCA_STORE, ROOT, machine, workstation

COMMAND_ID = "slopmeister-phone-claude"
KEPT = {"id": "operator-command", "label": "Keep", "command": "echo keep"}


def live_settings() -> dict:
    """Orca's settings with one stale managed command, one unmanaged command and private values."""
    wanted = orca._wanted()
    stale = next(item for item in wanted["terminalQuickCommands"] if item["id"] == COMMAND_ID)
    stale = {**stale, "label": "Old label", "scope": {"type": "repo", "repoId": "old-repository"}}
    return {
        **wanted,
        "telemetry": {"optedIn": False, "installId": "private-value"},
        "terminalQuickCommands": [KEPT, stale],
        "unmanaged": {"badge": "blue"},
    }


def test_orca_install_sends_managed_commands_to_the_running_orca(tmp_path):
    """Bug: the install wrote Orca's files, lost an unmanaged command or printed private state."""
    home, bin_dir = machine(tmp_path)
    store = profile(home, live_settings())
    before = store.read_bytes()
    with Runtime(home, live_settings()) as runtime:
        result = workstation(home, bin_dir, "install", ORCA_STORE)
        assert result.returncode == 0, result.stderr
        commands = runtime.settings["terminalQuickCommands"]
        assert commands[0] == KEPT
        assert [item for item in commands if item["id"] == COMMAND_ID][0][
            "label"
        ] == "Claude dispatcher"
        assert {item["id"] for item in commands[1:]} == {
            item["id"] for item in orca._wanted()["terminalQuickCommands"]
        }
        updates = [m for m in runtime.methods() if m.startswith("settings.update")]
        assert updates == ["settings.updateTerminalQuickCommands"] * 3
        assert runtime.settings["unmanaged"] == {"badge": "blue"}
        for private in (TOKEN, "private-value"):
            assert private not in result.stdout + result.stderr
        assert store.read_bytes() == before
        saved = next((home / ".slopmeister-backup").glob(f"*/{ORCA_STORE}.settings.json"))
        assert json.loads(saved.read_text()) == live_settings()
        # Orca saves its database on its own schedule, a repeat asks the runtime and sends nothing.
        runtime.requests.clear()
        assert workstation(home, bin_dir, "install", ORCA_STORE).returncode == 0
        assert not [m for m in runtime.methods() if m.startswith("settings.update")]
        assert len(list((home / ".slopmeister-backup").glob(f"*/{ORCA_STORE}.settings.json"))) == 1


def test_another_theme_and_a_hand_set_key_let_the_install_finish(tmp_path):
    """Bug: a fresh Orca with its default theme or telemetry on stopped the whole install."""
    home, bin_dir = machine(tmp_path)
    live = {**live_settings(), "terminalThemeDark": "Other", "telemetry": {"optedIn": True}}
    profile(home, live)
    with Runtime(home, live):
        result = workstation(home, bin_dir, "install", "--all")
    assert result.returncode == 0, result.stderr
    assert (home / ".claude/CLAUDE.md").is_file() and "  built: " in result.stdout
    diff = workstation(home, bin_dir, "diff").stdout
    for output in (result.stdout, diff):
        assert 'set by hand in Orca\'s Settings: telemetry = {"optedIn": false}' in output
        assert "Theme" not in output


BY_HAND = {
    "telemetry": ({"optedIn": True}, '{"optedIn": false}'),
    "notifications": ({"enabled": False}, '{"enabled": true, "agentTaskComplete": true}'),
    "experimentalAgentHibernation": (True, "false"),
}


@pytest.mark.parametrize("key", BY_HAND)
def test_key_without_a_route_is_named_and_never_claimed(tmp_path, monkeypatch, capsys, key):
    """Bug: one of these keys stopped a first install, or the install claimed that it set one."""
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "darwin")
    home, (other, managed) = tmp_path / "home", BY_HAND[key]
    live = {**orca._wanted(), key: other}
    profile(home, live)
    line = f"  set by hand in Orca's Settings: {key} = {managed}"
    with Runtime(home, live) as runtime:
        assert install.install(home, {orca.NAME, ".claude/CLAUDE.md"}) == 2
        assert capsys.readouterr().out.splitlines()[:3] == [
            "  installed: .slopmeister/checkout",
            "  installed: .claude/CLAUDE.md",
            line,
        ]
        assert install.install(home, {orca.NAME}) == 0
        assert capsys.readouterr().out.splitlines() == [line, "", "Nothing installed."]
        assert not [method for method in runtime.methods() if "update" in method]
    assert orca.change(home).splitlines()[1:] == [line]


def test_orca_diff_never_prints_live_state(tmp_path):
    """Bug: home:diff exposed an unrelated private value in Orca's settings."""
    home, bin_dir = machine(tmp_path)
    profile(home, {**live_settings(), "private": "keep-this-secret"})
    output = workstation(home, bin_dir, "diff").stdout
    assert f"differs: {ORCA_STORE} managed Orca settings" in output
    assert "private-value" not in output and "keep-this-secret" not in output


def test_closed_orca_refuses_its_install_before_any_write(tmp_path):
    """Bug: a closed Orca let the install write other files and then fail or claim success."""
    home, bin_dir = machine(tmp_path)
    store = profile(home, live_settings())
    before = store.read_bytes()
    for selection in ("--all", ORCA_STORE):
        result = workstation(home, bin_dir, "install", selection)
        assert result.returncode != 0 and "open Orca and retry; nothing written" in result.stderr
        assert store.read_bytes() == before
        assert not (home / ".claude").exists() and not (home / ".slopmeister-backup").exists()


def test_named_global_install_works_while_orca_runs(tmp_path):
    """Bug: a global instruction refresh is blocked by unrelated live Orca state."""
    home, bin_dir = machine(tmp_path)
    original_orca = (home / ORCA_STORE).read_bytes()
    fake_binary(
        bin_dir,
        "orca",
        "printf '%s\n' "
        '\'{"ok":true,"result":{"app":{"running":true},"runtime":{"reachable":true}}}\'',
    )
    result = workstation(home, bin_dir, "install", ".claude/CLAUDE.md", ".codex/AGENTS.md")
    assert result.returncode == 0, result.stderr
    assert "Installed 3 file(s)" in result.stdout
    assert (home / ".slopmeister/checkout").is_symlink()
    for name, source in (
        (".claude/CLAUDE.md", "dist/claude/CLAUDE.md"),
        (".codex/AGENTS.md", "dist/codex/AGENTS.md"),
    ):
        assert (home / name).read_bytes() == (ROOT / source).read_bytes()
    assert (home / ORCA_STORE).read_bytes() == original_orca


def test_doctor_reports_orca_hooks_off_from_the_two_cli_replies(tmp_path):
    """Bug: doctor trusted ok:true while Orca's status hooks were disabled."""
    home, bin_dir = machine(tmp_path)
    fake_binary(
        bin_dir,
        "orca",
        "case \"$1\" in status) printf '%s\\n' "
        '\'{"ok":true,"result":{"app":{"running":true},"runtime":{"reachable":true}}}\';; '
        "agent) printf '%s\\n' "
        '\'{"ok":true,"result":{"enabled":false,"statuses":[]}}\';; esac',
    )
    result = workstation(home, bin_dir, "doctor")
    assert result.returncode == 0
    found = {item["name"]: item for item in json.loads(result.stdout)}
    assert (found["orca:runtime"]["status"], found["orca:runtime"]["evidence"]) == ("ok", "running")
    assert (found["orca:hooks"]["status"], found["orca:hooks"]["evidence"]) == ("problem", "off")


def test_template_uses_manual_agent_defaults_and_safe_quick_commands():
    """Bug: Orca's direct launcher silently used bypass flags or a Codex home from its daemon."""
    settings = orca._wanted()
    assert settings["agentDefaultArgs"]
    assert set(settings["agentDefaultArgs"].values()) == {""}
    commands = settings["terminalQuickCommands"]
    assert len(commands) == 3
    for item in commands:
        assert item["action"] == "terminal-command" and item["appendEnter"] is True
        assert item["scope"] == {"type": "global"}
    for item in commands[:2]:
        assert item["command"].startswith("/bin/zsh -lc 'cd ")
    assert commands[0]["command"].endswith("task dispatch -- claude --host-name'")
    assert commands[1]["command"].endswith("task dispatch -- codex --host-name'")
    assert 'CODEX_HOME="$HOME/.codex"' in commands[1]["command"]
    # Typed into the terminal itself, where Orca's `claude` function applies the selected account.
    assert commands[2]["command"] == "claude auth login --claudeai"
