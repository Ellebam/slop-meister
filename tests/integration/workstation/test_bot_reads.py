"""A plot's bot gets its own plot's read actions in its folder, never another plot's or a write."""

import json
import os
import stat

import pytest

from slopmeister import paths
from slopmeister.workstation import bot_reads, state
from tests.integration.install.helpers import profile, unlock_deliveries
from tests.support.workstation import ROOT, machine, workstation

DIST = ROOT / "dist/claude/bots"
TREE = ".orca/bots/lead/.claude/service-actions"
CERTIFICATE = ("password_ref", "certificate_document")
# Only the first serves a plot with reads.
SETTLED = ("lead", "dispatcher")


def _settings(bot):
    return f".orca/bots/{bot}/.claude/settings.json"


def _profile(home, plot, action):
    """A PAT-only profile whose user and origin name its plot, so a swap shows."""
    data = {key: value for key, value in profile(plot).items() if key not in CERTIFICATE}
    data |= dict(action=action, origin=f"https://{plot}.example.invalid", expected_user=plot)
    data["token_file"] = str(home / f"missing-{plot}.env")
    path = home / ".config/slopmeister/access" / plot / f"{action}.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data))
    path.chmod(0o600)
    return data


def _profiles(home):
    for plot in ("example-client", "example-app"):
        for action in ("jira-read", "confluence-read", "jira-write"):
            _profile(home, plot, action)


def _tree(home):
    root = home / TREE
    return {
        str(path.relative_to(root)): stat.S_IMODE(path.lstat().st_mode)
        for path in [root, *root.rglob("*")]
    }


def test_a_bots_settings_allow_only_its_own_plots_reads():
    """Bug: a bot gets another plot's reader, a write action, or a bot without reads changes."""
    shared = (DIST / "bot-settings.json.tmpl").read_text()
    lead = json.loads((DIST / "lead/settings.json.tmpl").read_text())["permissions"]
    added = [rule for rule in lead["allow"] if "service-actions" in rule]
    assert added == [
        f"Bash($HOME/{TREE}/jira-read/entry.py *)",
        f"Bash($HOME/{TREE}/confluence-read/entry.py *)",
    ]
    assert f"Edit(/$HOME/{TREE}/**)" in lead["deny"]
    assert not [rule for rule in lead["allow"] + lead.get("ask", []) if "write" in rule]
    assert [path.parent.name for path in DIST.glob("*/settings.json.tmpl")] == ["lead"]
    assert json.loads(shared)["permissions"]["allow"] == [
        rule for rule in lead["allow"] if rule not in added
    ]


def test_home_install_gives_a_bot_only_its_own_plots_read_trees(tmp_path):
    """Bug: the bot's folder gets the other plot's profile, a write tree, or an open tree."""
    home, bin_dir = machine(tmp_path)
    _profiles(home)
    try:
        run = workstation(home, bin_dir, "install", TREE, *(_settings(bot) for bot in SETTLED))
        assert run.returncode == 0, run.stderr
        assert f"installed: {TREE}" in run.stdout
        assert [
            f"Bash({home}/{TREE}/jira-read/entry.py *)"
            in json.loads((home / _settings(bot)).read_text())["permissions"]["allow"]
            for bot in SETTLED
        ] == [True, False]
        tree = _tree(home)
        assert {name.split("/")[0] for name in tree if name != "."} == {
            "jira-read", "confluence-read"
        }  # fmt: skip
        for action in ("jira-read", "confluence-read"):
            config = json.loads((home / TREE / action / "config.json").read_text())
            assert (
                config["expected_user"] == "example-client" and config["plot"] == "example-client"
            )
            assert tree[f"{action}/config.json"] == 0o400
            assert tree[f"{action}/entry.py"] == 0o555
            assert tree[f"{action}/revision"] == 0o444
        assert {mode for name, mode in tree.items() if (home / TREE / name).is_dir()} == {0o555}
        assert not (home / ".orca/bots/lead/.codex").exists()
        assert not (home / ".orca/bots/dispatcher/.claude/service-actions").exists()
        assert _trusted(home / ".claude.json") == [str(home / ".orca/bots/lead")]
        diff = workstation(home, bin_dir, "diff").stdout
        assert f"unchanged: {TREE}" in diff and "example-client.example.invalid" not in diff
    finally:
        unlock_deliveries(home)


def test_a_removed_profile_retires_its_reader(tmp_path):
    """Bug: the bot keeps an approval-free reader after the operator removes its profile."""
    home, bin_dir = machine(tmp_path)
    _profiles(home)
    try:
        assert workstation(home, bin_dir, "install", "--all").returncode == 0
        assert (home / TREE / "confluence-read/entry.py").is_file()
        (home / ".config/slopmeister/access/example-client/confluence-read.json").unlink()
        diff = workstation(home, bin_dir, "diff").stdout
        assert f"--- {TREE} ---\n  would remove: confluence-read" in diff
        run = workstation(home, bin_dir, "install", TREE)
        assert run.returncode == 0, run.stderr
        assert {name.split("/")[0] for name in _tree(home) if name != "."} == {"jira-read"}
        backups = list((home / ".slopmeister-backup").glob(f"*/{TREE}/confluence-read/entry.py"))
        assert len(backups) == 1
    finally:
        unlock_deliveries(home)


def test_every_bot_folder_is_trusted_without_a_read(tmp_path):
    """Bug: Claude skips an untrusted bot's settings, so its deny list never loads."""
    home, bin_dir = machine(tmp_path)
    dispatcher = ".orca/bots/dispatcher/.claude/service-actions"
    diff = workstation(home, bin_dir, "diff").stdout
    assert f"--- {dispatcher} ---\n  would trust its folder for Claude" in diff
    assert workstation(home, bin_dir, "install", TREE, dispatcher).returncode == 0
    assert not (home / TREE).exists() and not (home / dispatcher).exists()
    assert sorted(_trusted(home / ".claude.json")) == [
        str(home / ".orca/bots/dispatcher"), str(home / ".orca/bots/lead")
    ]  # fmt: skip
    assert f"unchanged: {dispatcher}" in workstation(home, bin_dir, "diff").stdout


def test_a_scratch_install_leaves_the_selected_account_unchanged(tmp_path, monkeypatch):
    """Bug: the selection of the caller's Orca terminal sent the trust write to a real account."""
    home, bin_dir = machine(tmp_path)
    account, pointer = tmp_path / "account", tmp_path / "selection"
    account.mkdir()
    (account / ".claude.json").write_text("{}\n")
    pointer.write_text(f"{account}\n")
    monkeypatch.setenv("ORCA_CLAUDE_PROFILE_POINTER", str(pointer))
    install = workstation(home, bin_dir, "install", "--all")
    assert install.returncode == 0, install.stderr
    assert (account / ".claude.json").read_text() == "{}\n"
    assert str(home / ".orca/bots/lead") in _trusted(home / ".claude.json")


def _trusted(store):
    projects = json.loads(store.read_text())["projects"]
    return [key for key, entry in projects.items() if entry.get("hasTrustDialogAccepted")]


def test_a_bot_folder_untrusted_in_the_selected_store_is_trusted_by_install(tmp_path):
    """Bug: Claude ignores an untrusted bot folder's settings, so auto mode refuses its read."""
    home, bin_dir = machine(tmp_path)
    _profile(home, "example-client", "jira-read")
    first, second = tmp_path / "first", tmp_path / "second"
    try:
        assert (
            workstation(home, bin_dir, "install", TREE, CLAUDE_CONFIG_DIR=str(first)).returncode
            == 0
        )
        assert _trusted(first / ".claude.json") == [str(home / ".orca/bots/lead")]
        # An account switch in Orca starts the bot with a store that does not trust its folder.
        diff = workstation(home, bin_dir, "diff", CLAUDE_CONFIG_DIR=str(second)).stdout
        assert f"--- {TREE} ---\n  would trust its folder for Claude" in diff
        assert (
            workstation(home, bin_dir, "install", TREE, CLAUDE_CONFIG_DIR=str(second)).returncode
            == 0
        )
        assert _trusted(second / ".claude.json") == [str(home / ".orca/bots/lead")]
        # The trust-only install leaves the reader a running bot uses in place.
        assert len(list((home / ".slopmeister-backup").glob(f"*/{TREE}"))) == 0
    finally:
        unlock_deliveries(home)


def test_install_outside_orca_trusts_the_folder_in_the_account_orca_selected(tmp_path, monkeypatch):
    """Bug: install from a plain shell trusts the system store, Orca starts the bot elsewhere."""
    home, bin_dir = machine(tmp_path)
    _profile(home, "example-client", "jira-read")
    account = tmp_path / "account"
    account.mkdir()
    # The same system the install below runs as.
    monkeypatch.setenv(paths.PLATFORM_VARIABLE, "darwin")
    selection = paths.claude_selection(home)
    selection.parent.mkdir(parents=True)
    selection.write_text(f"{account}\n")
    try:
        assert workstation(home, bin_dir, "install", TREE).returncode == 0
        assert _trusted(account / ".claude.json") == [str(home / ".orca/bots/lead")]
        assert not (home / ".claude.json").exists()
    finally:
        unlock_deliveries(home)


def test_an_unreadable_store_blocks_only_the_bot_trust(tmp_path):
    """Bug: a malformed Claude store ends diff, drift and every install with no report."""
    home, bin_dir = machine(tmp_path)
    _profile(home, "example-client", "jira-read")
    (home / ".claude.json").write_text("{")
    diff = workstation(home, bin_dir, "diff")
    assert diff.returncode == 0 and "would trust its folder for Claude" in diff.stdout
    run = workstation(home, bin_dir, "install", TREE)
    assert "does not parse as Claude JSON" in run.stdout + run.stderr
    assert (home / ".claude.json").read_text() == "{"
    (home / ".claude.json").chmod(0)
    assert "would trust its folder for Claude" in workstation(home, bin_dir, "diff").stdout
    unlock_deliveries(home)


def test_an_invalid_profile_is_refused_and_named(tmp_path):
    home, bin_dir = machine(tmp_path)
    data = _profile(home, "example-client", "jira-read")
    path = home / ".config/slopmeister/access/example-client/jira-read.json"
    path.write_text(json.dumps(data | {"plot": "example-app"}))
    assert f"profile invalid: {TREE}" in workstation(home, bin_dir, "diff").stdout
    assert TREE in [item.name for item in state.pending(home)]
    run = workstation(home, bin_dir, "install", TREE)
    assert f"profile invalid: {TREE}" in run.stdout and not (home / TREE).exists()


def test_a_symlinked_bot_folder_is_refused(tmp_path):
    """Bug: a linked .claude folder sends the profile copy and the allowed entry elsewhere."""
    home, bin_dir = machine(tmp_path)
    _profile(home, "example-client", "jira-read")
    outside = tmp_path / "outside"
    outside.mkdir()
    (home / ".orca/bots/lead/.claude").symlink_to(outside)
    run = workstation(home, bin_dir, "install", TREE)
    assert run.returncode != 0 and "unsafe symlink" in run.stderr
    assert list(outside.iterdir()) == []


def test_a_profile_that_is_not_a_file_is_named_without_blocking(tmp_path):
    """Bug: a named pipe at a profile path stalls every workstation diff and install."""
    home, bin_dir = machine(tmp_path)
    path = home / ".config/slopmeister/access/example-client/jira-read.json"
    path.parent.mkdir(parents=True)
    os.mkfifo(path)
    assert f"profile invalid: {TREE}" in workstation(home, bin_dir, "diff").stdout


def _fail_staging_lock(monkeypatch):
    """Records the staging folder's mode at each write, then refuses to lock the staged tree."""
    modes, write, lock = [], bot_reads.write_file, bot_reads._lock

    def private_write(path, value):
        staging = next(p for p in path.parents if p.name.startswith(bot_reads.STAGING))
        modes.append(stat.S_IMODE(staging.stat().st_mode))
        write(path, value)

    def failing_lock(root, mode):
        if root.name.startswith(bot_reads.STAGING) and mode == bot_reads.LOCKED:
            raise PermissionError("chmod refused")
        lock(root, mode)

    monkeypatch.setattr(bot_reads, "write_file", private_write)
    monkeypatch.setattr(bot_reads, "_lock", failing_lock)
    return modes


def test_a_failed_update_keeps_the_live_reader_and_no_open_copy(tmp_path, monkeypatch):
    """Bug: an update writes the profile copy readable by others or loses the live reader."""
    home, _ = machine(tmp_path)
    backups = home / ".slopmeister-backup"
    _profile(home, "example-client", "jira-read")
    try:
        bot_reads.install(home, backups / "1", TREE)
        before = _tree(home)
        _profile(home, "example-client", "confluence-read")
        modes = _fail_staging_lock(monkeypatch)
        with pytest.raises(PermissionError):
            bot_reads.install(home, backups / "2", TREE)
        assert modes and set(modes) == {0o700}
        assert _tree(home) == before
        assert [path.name for path in (home / TREE).parent.iterdir()] == ["service-actions"]
    finally:
        unlock_deliveries(home)


def test_a_plot_that_drops_its_last_read_retires_the_bots_tree(tmp_path, monkeypatch):
    """Bug: the bot keeps a reader and its profile copy after its plot selects no read."""
    home, _ = machine(tmp_path)
    _profile(home, "example-client", "jira-read")
    try:
        bot_reads.install(home, home / ".slopmeister-backup/1", TREE)
        monkeypatch.setattr(bot_reads, "reads", lambda declarations: {})
        bot_reads._bots.cache_clear()
        assert TREE in bot_reads.names()
        bot_reads.install(home, home / ".slopmeister-backup/2", TREE)
        assert not (home / TREE).exists()
    finally:
        bot_reads._bots.cache_clear()
        unlock_deliveries(home)


@pytest.mark.parametrize("bot", SETTLED)
def test_home_diff_never_prints_a_bots_settings(tmp_path, bot):
    """Bug: a key in the env section of a bot's Claude settings reaches the agent's log."""
    home, bin_dir = machine(tmp_path)
    settings = home / _settings(bot)
    settings.parent.mkdir(parents=True)
    settings.write_text('{"env": {"ANTHROPIC_API_KEY": "fake-key-value-7f3a"}}\n')
    output = workstation(home, bin_dir, "diff").stdout
    assert f"--- {_settings(bot)} ---\n  differs: 1 live lines" in output
    assert "fake-key-value-7f3a" not in output
