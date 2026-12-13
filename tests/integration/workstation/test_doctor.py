"""The doctor reports each requirement from its own evidence and writes nothing."""

from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import re
import shutil
import time

import pytest

from slopmeister import paths
from slopmeister.workstation import doctor, manifest, rules, tools
from tests.support.fakes import fake_binary, memory_database
from tests.support.workstation import (
    AGENT_TOOLS,
    HOST_BOUND,
    MAC_BUNDLE,
    RUNNING,
    healthy,
    machine,
    results,
    workstation,
)

DENY = "Bash(gh auth token *)"
PRIVATE = "Bash(private-live-approval *)"


def tree(root: Path) -> dict[str, bytes | None]:
    return {
        str(path.relative_to(root)): path.read_bytes() if path.is_file() else None
        for path in sorted(root.rglob("*"))
    }


@pytest.mark.parametrize("dangling", [False, True])
def test_linked_browser_data_does_not_stop_the_doctor(tmp_path, dangling, monkeypatch):
    home, tools = machine(tmp_path)
    monkeypatch.delenv("XDG_DATA_HOME", raising=False)
    target = tmp_path / "data"
    if not dangling:
        target.mkdir()
    link = home / ".local/share"
    link.symlink_to(target)
    report = results(home, tools)
    assert "home-install" in report and "git:identity" in report
    browser = report["agent-browser"]
    assert browser["status"] == "problem" and str(link) in browser["evidence"]
    assert "XDG_DATA_HOME" in browser["fix"]


def test_machine_reports_every_requirement_and_missing_grove_setup(tmp_path):
    """Bug: a requirement silently drops out of the report or reads ok with no evidence."""
    found = results(*healthy(tmp_path))
    problems = {name for name, item in found.items() if item["status"] != "ok"}
    assert problems <= HOST_BOUND | {"grove"}
    assert found["grove"]["status"] == "optional"
    expected = (
        {f"tool:{spec.id}" for spec in tools.checked("darwin")}
        | {f"login:{spec.id}" for spec in tools.login_tools("darwin")}
        | {
            f"launchd:{manifest.VAULT_LABEL}",
            f"launchd:{manifest.CLAUDE_LABEL}",
            "orca:runtime",
            "orca:hooks",
            "home-install",
            "codex:plugin-hooks",
            "bots",
            "memory:claude",
            "memory:codex",
            "vault",
            "vault-repository",
            "vault-history",
            "vault-local",
            "grove",
            "git:identity",
            "git:signing",
            "op:tokens",
            "agent-browser",
            "checkout",
            "session-permissions",
            "context-meter",
            "power:sleep",
        }
    )
    assert set(found) == expected | HOST_BOUND


def test_doctor_writes_nothing(tmp_path):
    """Bug: the read-only report changes the home it inspects, including LaunchAgents."""
    home, bin_dir = healthy(tmp_path)
    before = tree(home)
    results(home, bin_dir)
    assert tree(home) == before


@pytest.mark.parametrize("platform", ["darwin", "linux"])
@pytest.mark.parametrize(
    "relative",
    [
        ".claude/projects/example/memory/MEMORY.md",
        ".codex/memories/MEMORY.md",
        ".codex/memories_v2/summary.md",
        ".codex/memories_1.sqlite",
        ".codex/memories_1.sqlite-wal",
    ],
)
def test_doctor_reports_remaining_memory_without_exposing_its_text(tmp_path, platform, relative):
    home, bin_dir = healthy(tmp_path, platform)
    store = home / relative
    store.parent.mkdir(parents=True, exist_ok=True)
    with ExitStack() as resources:
        if ".sqlite" in store.name:
            database = resources.enter_context(
                closing(memory_database(store.with_name("memories_1.sqlite")))
            )
            database.execute(
                "PRAGMA journal_mode=WAL"
                if store.name.endswith("-wal")
                else "PRAGMA journal_mode=DELETE"
            )
            database.execute(
                "INSERT INTO stage1_outputs VALUES(?)", ("private-memory-do-not-print",)
            )
            database.commit()
        else:
            store.write_bytes(b"private-memory-do-not-print")
            store.chmod(0)
        before = store.stat().st_mtime_ns
        found = results(home, bin_dir, platform)
        tool = "claude" if ".claude/" in relative else "codex"
        assert found[f"memory:{tool}"]["status"] == "problem"
        assert "populated" in found[f"memory:{tool}"]["evidence"]
        assert "private-memory-do-not-print" not in json.dumps(found)
        assert store.stat().st_mtime_ns == before


@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_doctor_reports_reenabled_switch_as_home_install_defect(tmp_path, tool):
    home, bin_dir = healthy(tmp_path)
    path = home / f".{tool}" / ("settings.json" if tool == "claude" else "config.toml")
    text = path.read_text()
    path.write_text(
        text.replace('"autoMemoryEnabled": false', '"autoMemoryEnabled": true')
        if tool == "claude"
        else text.replace("memories = false", "memories = true")
    )
    found = results(home, bin_dir)
    assert found["home-install"]["status"] == "problem"
    assert str(path.relative_to(home)) in found["home-install"]["evidence"]


def _missing_tool(home, bin_dir):
    # A user-level tool, so no system path on any machine can hold a real one.
    (bin_dir / "uv").unlink()


def _gh_logged_out(home, bin_dir):
    fake_binary(bin_dir, "gh", "echo 'You are not logged into any GitHub hosts' >&2; exit 1")


def _glab_logged_out(home, bin_dir):
    fake_binary(bin_dir, "glab", "echo 'No GitLab instances have been authenticated' >&2; exit 1")


def _claude_logged_out(home, bin_dir):
    fake_binary(bin_dir, "claude", "printf '{\"loggedIn\": false}\\n'")


def _claude_agent_unloaded(home, bin_dir):
    script = f'case "$2" in *{manifest.CLAUDE_LABEL}) exit 113;; *) {RUNNING};; esac'
    fake_binary(bin_dir, "launchctl", script)


def _vault_agent_unloaded(home, bin_dir):
    script = f'case "$2" in *{manifest.VAULT_LABEL}) exit 113;; *) {RUNNING};; esac'
    fake_binary(bin_dir, "launchctl", script)


def _claude_agent_stopped(home, bin_dir):
    stopped = "printf 'state = not running\\n'"
    script = f'case "$2" in *{manifest.CLAUDE_LABEL}) {stopped};; *) {RUNNING};; esac'
    fake_binary(bin_dir, "launchctl", script)


def _orca_closed(home, bin_dir):
    reply = '{"ok":true,"result":{"app":{"running":false},"runtime":{"reachable":false}}}'
    fake_binary(bin_dir, "orca", f"printf '%s\\n' '{reply}'")


def _home_entry_changed(home, bin_dir):
    (home / ".claude/CLAUDE.md").write_text("edited by hand\n")


def _vault_missing(home, bin_dir):
    (home / paths.DEFAULT_VAULT / "note.md").unlink()


def _vault_repository_empty(home, bin_dir):
    (home / manifest.VAULT_REPOSITORY / "HEAD").unlink()


def _vault_repository_missing(home, bin_dir):
    shutil.rmtree(home / manifest.VAULT_REPOSITORY)


def _bundle_missing(home, bin_dir):
    ((home / paths.DEFAULT_VAULT).parent / MAC_BUNDLE).unlink()


def _bundle_stale(home, bin_dir):
    old = time.time() - 3 * 24 * 60 * 60
    os.utime((home / paths.DEFAULT_VAULT).parent / MAC_BUNDLE, (old, old))


def _deny_rule_absent(home, bin_dir):
    live = home / rules.CLAUDE_LIVE
    settings = json.loads(live.read_text())
    settings["permissions"]["deny"].remove(DENY)
    settings["permissions"].setdefault("allow", []).append(PRIVATE)
    live.write_text(json.dumps(settings))


def _live_rules_unreadable(home, bin_dir):
    (home / rules.CLAUDE_LIVE).write_text("{ not json")


@pytest.mark.parametrize(
    ("breakage", "name"),
    [
        (_missing_tool, "tool:uv"),
        (_gh_logged_out, "login:gh"),
        (_claude_logged_out, "login:claude"),
        (_claude_agent_unloaded, f"launchd:{manifest.CLAUDE_LABEL}"),
        (_vault_agent_unloaded, f"launchd:{manifest.VAULT_LABEL}"),
        (_claude_agent_stopped, f"launchd:{manifest.CLAUDE_LABEL}"),
        (_orca_closed, "orca:runtime"),
        (_home_entry_changed, "home-install"),
        (_vault_missing, "vault"),
        (_vault_repository_missing, "vault-repository"),
        (_vault_repository_empty, "vault-repository"),
        (_bundle_missing, "vault-history"),
        (_bundle_stale, "vault-history"),
        (_deny_rule_absent, "home-install"),
        (_live_rules_unreadable, "home-install"),
    ],
)
def test_each_breakage_is_a_problem_with_evidence(tmp_path, breakage, name):
    """Bug: a broken requirement reads ok, or another requirement takes the blame."""
    home, bin_dir = healthy(tmp_path)
    breakage(home, bin_dir)
    found = results(home, bin_dir)
    assert found[name]["status"] == "problem"
    blamed = {key for key, item in found.items() if item["status"] == "problem"}
    # A closed Orca cannot answer the hooks question, which is unknown, not a problem.
    assert blamed - HOST_BOUND == {name}


def test_logged_out_optional_glab_is_optional_not_problem(tmp_path):
    home, bin_dir = healthy(tmp_path)
    _glab_logged_out(home, bin_dir)
    found = results(home, bin_dir)
    assert found["login:glab"]["status"] == "optional"
    assert "off:" in found["login:glab"]["evidence"]
    assert found["login:glab"]["fix"].startswith("optional;")


def test_a_glab_login_report_never_carries_the_command_output(tmp_path):
    """Bug: glab names its hosts in the status output, and the report passes them on."""
    home, bin_dir = healthy(tmp_path)
    fake_binary(bin_dir, "glab", "echo 'private-host.example token: glpat-secret'; exit 1")
    run = workstation(home, bin_dir, "doctor")
    assert "private-host" not in run.stdout + run.stderr
    assert "glpat" not in run.stdout + run.stderr


def test_entries_waiting_for_the_vault_repository_are_not_reported_ok(tmp_path):
    """Bug: the exclude file waiting for the vault repository read as a matching home install."""
    home, bin_dir = healthy(tmp_path)
    _vault_repository_missing(home, bin_dir)
    found = results(home, bin_dir)["home-install"]
    assert found["status"] == "unknown"
    assert f"{manifest.VAULT_REPOSITORY}/info/exclude" in found["evidence"]


def test_a_missing_deny_rule_reports_owned_policy_and_no_live_content(tmp_path):
    """Bug: a deny rule missing from the live file stays invisible, or live approvals leak."""
    home, bin_dir = healthy(tmp_path)
    _deny_rule_absent(home, bin_dir)
    run = workstation(home, bin_dir, "doctor")
    found = {item["name"]: item for item in json.loads(run.stdout)}
    assert "differs: .claude/settings.json" in found["home-install"]["evidence"]
    assert "private-live-approval" not in run.stdout + run.stderr


def test_a_stopped_job_is_named_with_its_log(tmp_path):
    """Bug: the job stops and the agent that finds it has no cause and no place to look."""
    home, bin_dir = healthy(tmp_path)
    _bundle_stale(home, bin_dir)
    found = results(home, bin_dir)["vault-history"]
    assert "older than two days" in found["evidence"]
    assert "vault-commit.log" in found["fix"] and "docs/vault-history-scheduled.md" in found["fix"]


def test_vault_walk_skips_a_vanished_note_only(tmp_path, monkeypatch):
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "darwin")
    note = tmp_path / "moving.md"
    note.touch()
    lstat = Path.lstat
    for error in (FileNotFoundError, PermissionError):

        def race(path, error=error):
            if path == note:
                raise error
            return lstat(path)

        monkeypatch.setattr(Path, "lstat", race)
        if error is FileNotFoundError:
            assert doctor._vault_local(tmp_path)[0].status == "ok"
        else:
            with pytest.raises(PermissionError):
                doctor._vault_local(tmp_path)


def test_helpers_doctor_and_checks_name_one_python_version():
    """Escaping bug: the checks test one Python while the installed helpers start another."""
    version = doctor.host.VERSION
    for helper in ("home/bin/op", "home/bin/slopmeister-prompt", "vault/bin/slopmeister-vault"):
        source = (paths.ROOT / "plots" / helper).read_text()
        line = next(line for line in source.splitlines() if line.startswith("for python in "))
        selected = line.removeprefix("for python in ").removesuffix("; do").split()
        assert tuple(selected) == doctor.host.PYTHONS, helper
        assert set(re.findall(r"[Pp]ython ?(3\.\d+)", source)) == {version}, helper
    lock = (paths.ROOT / "plots/vault/bin/vault-lock.py").read_text().splitlines()[0]
    assert lock == f"#!/usr/bin/env python{version}"


def test_doctor_login_probes_run_only_the_stubs_of_a_bare_machine(tmp_path):
    """Escaping bug: a test that skips healthy() lets the doctor run the host's own glab or gh."""
    home, bin_dir = machine(tmp_path)
    # Only bin_dir is on PATH, so a probe that is not a stub there cannot run at all.
    run = workstation(home, bin_dir, "doctor", PATH=str(bin_dir))
    assert run.returncode == 0, run.stderr
    found = {item["name"]: item for item in json.loads(run.stdout)}
    for name in AGENT_TOOLS:
        assert found[f"login:{name}"]["status"] != "unknown", found[f"login:{name}"]


LINUX_SYSTEMCTL = (
    'case "$2" in is-active) echo active;; is-enabled) echo enabled;; '
    "is-failed) echo inactive; exit 1;; esac"
)


@pytest.mark.parametrize("platform", ["darwin", "linux"])
def test_doctor_without_optional_tools_reports_optional_not_problem(
    tmp_path, monkeypatch, platform
):
    """Bug: a fresh machine without optional tools either hides them or marks them as problems."""
    home, bin_dir = healthy(tmp_path, platform)
    if platform == "linux":
        fake_binary(bin_dir, "systemctl", LINUX_SYSTEMCTL)
        fake_binary(bin_dir, "loginctl", "echo yes")
    (bin_dir / "git").symlink_to(shutil.which("git") or "/usr/bin/git")
    optional = [spec for spec in tools.checked(platform) if not spec.is_required(platform)]
    for spec in optional:
        if spec.binary:
            (bin_dir / spec.binary).unlink(missing_ok=True)
    for folder in (
        home / "Library/CloudStorage",
        home / "Library/Application Support/orca/plugins",
    ):
        shutil.rmtree(folder, ignore_errors=True)
    (home / ".config/opencode/opencode.json").unlink(missing_ok=True)
    monkeypatch.setattr(tools, "macos_app", lambda _path: None)
    run = workstation(home, bin_dir, "doctor", SLOPMEISTER_PLATFORM=platform, PATH=str(bin_dir))
    assert run.returncode == 0, run.stderr
    found = {item["name"]: item for item in json.loads(run.stdout)}
    for spec in optional:
        if platform == "linux" and spec.id == "rclone":
            continue
        row = found[f"tool:{spec.id}"]
        assert row["status"] == "optional" and "off:" in row["evidence"]
        assert row["fix"].startswith("optional;")
        if spec.login_check and not spec.login_check.startswith("external:"):
            assert found[f"login:{spec.id}"]["status"] == "optional"
    assert found["agent-browser"]["status"] == found["context-meter"]["status"] == "optional"
    problems = {name for name, item in found.items() if item["status"] == "problem"}
    assert problems - HOST_BOUND - ({"tool:rclone"} if platform == "linux" else set()) == set()
