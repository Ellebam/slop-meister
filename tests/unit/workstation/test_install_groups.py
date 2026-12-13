"""Named home-install groups and bounded launchd bootout wait."""

from __future__ import annotations

from pathlib import Path
import subprocess

import pytest

from slopmeister.errors import SlopmeisterError, UsageError
from slopmeister.workstation import install, manifest


@pytest.mark.parametrize("platform", ["darwin", "linux"])
def test_install_groups_partition_every_manifest_entry(monkeypatch, platform):
    """Bug: named install groups omit an entry, put one in two groups, or expose empty orca."""
    monkeypatch.setattr(manifest.paths, "platform", lambda: platform)
    groups = manifest.groups()
    expected = (
        {"core", "policy", "bots", "services", "orca"}
        if platform == "darwin"
        else {"core", "policy", "bots", "services"}
    )
    assert set(groups) == expected
    assert "Library/LaunchAgents/local.vault-commit.plist" not in groups["core"]
    assert "Library/LaunchAgents/local.claude-remote-control.plist" not in groups["core"]
    assert (manifest.APPLET in groups["services"]) is (platform == "darwin")
    assert (manifest.APPLET in manifest.names()) is (platform == "darwin")
    all_grouped = [name for members in groups.values() for name in members]
    assert len(all_grouped) == len(set(all_grouped))
    assert manifest.METER_ENTRIES.isdisjoint(all_grouped)
    assert set(all_grouped) == set(manifest.names()) - manifest.METER_ENTRIES
    meter_names = [name for name in manifest.names() if name in manifest.METER_ENTRIES]
    assert meter_names and install.select(meter_names) == set(meter_names)
    assert install.select(["services"]).isdisjoint(manifest.METER_ENTRIES)


def test_select_accepts_groups_explicit_entries_and_refuses_unsupported_or_unknown(
    monkeypatch, tmp_path
):
    """Bug: group names are rejected, or empty/Linux `orca` writes an unrelated checkout link."""
    monkeypatch.setattr(manifest.paths, "platform", lambda: "darwin")
    groups = manifest.groups()
    assert install.select(["policy"]) == set(groups["policy"])
    assert install.select(["core", "policy"]) == set(groups["core"]) | set(groups["policy"])
    assert install.select(["orca", ".claude/CLAUDE.md"]) == set(groups["orca"]) | {
        ".claude/CLAUDE.md"
    }
    with pytest.raises(UsageError, match="unknown entries bogus"):
        install.select(["core", "bogus"])

    monkeypatch.setattr(manifest.paths, "platform", lambda: "linux")
    with pytest.raises(UsageError, match="unknown entries orca"):
        install.select(["orca"])
    assert install.install(tmp_path, set()) == 0
    assert not (tmp_path / ".slopmeister/checkout").exists()


def test_reload_waits_for_bootout_before_bootstrap(monkeypatch):
    """Bug: immediate bootstrap after async bootout races and fails with I/O error."""
    monkeypatch.setattr(install.paths, "platform", lambda: "darwin")
    calls: list[tuple[list[str], float]] = []
    print_codes = iter([0, 0, 113])

    def fake_run(command: list[str], **kwargs: object) -> subprocess.CompletedProcess:
        seconds = kwargs.get("seconds", install.SERVICE_TIMEOUT)
        calls.append((command, float(seconds) if isinstance(seconds, int | float) else 0.0))
        if command[:2] == ["launchctl", "print"]:
            return subprocess.CompletedProcess(command, next(print_codes))
        return subprocess.CompletedProcess(command, 0)

    slept: list[float] = []
    monkeypatch.setattr(install, "_run", fake_run)
    monkeypatch.setattr(install.time, "sleep", slept.append)

    assert install._reload(Path("/tmp/local.test.plist"), "local.test") is True
    assert [cmd[1] for cmd, _ in calls] == ["bootout", "print", "print", "print", "bootstrap"]
    assert all(sec <= install.BOOTOUT_WAIT for cmd, sec in calls if cmd[1] == "print")
    assert len(slept) == 2


def test_reload_bounds_bootout_wait_when_service_never_unloads(monkeypatch):
    """Bug: a slow print probe must stay within BOOTOUT_WAIT before bootstrap."""
    monkeypatch.setattr(install.paths, "platform", lambda: "darwin")
    now, calls = [0.0], []

    def fake_run(command: list[str], **kwargs: object) -> subprocess.CompletedProcess:
        calls.append(command)
        if command[1] == "print":
            sec = kwargs["seconds"]
            assert isinstance(sec, int | float) and sec == pytest.approx(0.25 - now[0])
            if sec < 0.02:
                now[0] += sec
                raise SlopmeisterError("launchctl install step timed out")
            now[0] += 0.02
            return subprocess.CompletedProcess(command, 0)
        return subprocess.CompletedProcess(command, 1 if command[1] == "bootstrap" else 0)

    monkeypatch.setattr(install, "_run", fake_run)
    monkeypatch.setattr(install, "BOOTOUT_WAIT", 0.25)
    monkeypatch.setattr(install, "BOOTOUT_STEP", 0.1)
    monkeypatch.setattr(install.time, "monotonic", lambda: now[0])
    monkeypatch.setattr(install.time, "sleep", lambda step: now.__setitem__(0, now[0] + step))

    assert install._reload(Path("/tmp/local.stuck.plist"), "local.stuck") is False
    assert now[0] == pytest.approx(0.25)
    assert calls[0][1] == "bootout" and calls[-1][1] == "bootstrap"


def test_reload_falls_through_to_bootstrap_when_print_probe_times_out(monkeypatch):
    """Bug: a timed-out print probe must not skip bootstrap and leave the job stopped."""
    monkeypatch.setattr(install.paths, "platform", lambda: "darwin")
    calls: list[list[str]] = []

    def timed_out(command: list[str], **_: object) -> subprocess.CompletedProcess:
        calls.append(command)
        if command[1] == "print":
            raise SlopmeisterError("launchctl install step timed out")
        return subprocess.CompletedProcess(command, 0)

    monkeypatch.setattr(install, "_run", timed_out)
    assert install._reload(Path("/tmp/local.slow.plist"), "local.slow") is True
    assert [cmd[1] for cmd in calls] == ["bootout", "print", "bootstrap"]


def test_reload_skips_print_wait_when_service_was_not_loaded(monkeypatch):
    """When bootout exits non-zero (not loaded), bootstrap runs immediately."""
    monkeypatch.setattr(install.paths, "platform", lambda: "darwin")
    calls: list[list[str]] = []

    def fake_run(command: list[str], **_: object) -> subprocess.CompletedProcess:
        calls.append(command)
        return subprocess.CompletedProcess(command, 3 if command[1] == "bootout" else 0)

    monkeypatch.setattr(install, "_run", fake_run)
    assert install._reload(Path("/tmp/local.new.plist"), "local.new") is True
    assert [cmd[1] for cmd in calls] == ["bootout", "bootstrap"]
