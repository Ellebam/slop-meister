"""A stuck service command must not continue installation or hide drift."""

import subprocess

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.workstation import drift, install


@pytest.mark.parametrize("platform,command", [("linux", "systemctl"), ("darwin", "launchctl")])
def test_service_timeout_stops_before_the_next_step(monkeypatch, tmp_path, platform, command):
    calls = []

    def stuck(argv, **options):
        calls.append(argv[0])
        raise subprocess.TimeoutExpired(argv, options.get("timeout", 0))

    monkeypatch.setattr(install.paths, "platform", lambda: platform)
    monkeypatch.setattr(subprocess, "run", stuck)
    with pytest.raises(SlopmeisterError, match=f"{command}.*timed out"):
        install._reload(tmp_path / "fixture.timer", "fixture")
    assert calls == [command]


def test_drift_timeout_cannot_look_like_an_unprepared_checkout(monkeypatch, tmp_path):
    def stuck(argv, **options):
        raise subprocess.TimeoutExpired(argv, options.get("timeout", 0))

    monkeypatch.setattr(subprocess, "run", stuck)
    monkeypatch.setattr(drift.state, "items", lambda home: [])
    with pytest.raises(SlopmeisterError, match="git drift inspection timed out"):
        drift.drift(tmp_path)


def test_applet_timeout_removes_only_its_new_incomplete_target(monkeypatch, tmp_path):
    target = tmp_path / install.APPLET

    def stuck(argv, **options):
        target.mkdir()
        raise subprocess.TimeoutExpired(argv, options.get("timeout", 0))

    monkeypatch.setattr(install.shutil, "which", lambda _: "/fixture/osacompile")
    monkeypatch.setattr(subprocess, "run", stuck)
    with pytest.raises(SlopmeisterError, match="osacompile.*timed out"):
        install._applet(tmp_path)
    assert not target.exists()
