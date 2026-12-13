"""The marked session every test of the op runs in, and the recorded browser profile."""

import json
import os
from pathlib import Path

import pytest

from slopmeister.session import (
    browser_display,
    browser_runtime,
    launch_identity,
    secret_approval,
    secret_run,
    secret_tier,
)
from slopmeister.session import browser_state as state
from tests.support.browser import Chrome
from tests.support.fakes import fake_binary
from tests.support.op_session import LISTS, ONE, TWO, private

# The entry kinds a delivered rules file holds, a tool name, both command forms and a path.
DENY = ["AskUserQuestion", "Bash(git commit -a)", "Bash(git commit -a *)", "Edit(~/state/**)"]


@pytest.fixture(autouse=True)
def private_runtime(monkeypatch, tmp_path):
    runtime = tmp_path / "runtime"
    runtime.mkdir(mode=0o700)
    monkeypatch.setenv("XDG_RUNTIME_DIR", str(runtime))
    monkeypatch.setattr(os, "confstr", lambda name: str(runtime))


def deliver_rules(workspace: Path) -> None:
    rules = workspace / secret_run.RULES
    rules.parent.mkdir(parents=True)
    rules.write_text(json.dumps({"permissions": {"deny": DENY}}))


@pytest.fixture
def session(monkeypatch, tmp_path):
    """A marked session on a machine with both tokens, every exec recorded and none run."""
    home = tmp_path / "home"
    files = home / secret_tier.DIRECTORY
    files.mkdir(parents=True, mode=0o700)
    private(files / "tier-one.token", ONE + "\n")
    private(files / "tier-two.token", TWO + "\n")
    private(files / secret_tier.LISTS, json.dumps(LISTS))
    real = fake_binary(tmp_path / "real", "op", "").parent
    monkeypatch.setattr(Path, "home", classmethod(lambda cls: home))
    workspace = tmp_path / "task-123"
    deliver_rules(workspace)
    thread = "11111111-1111-4111-8111-111111111111"
    monkeypatch.setenv("CODEX_THREAD_ID", thread)
    monkeypatch.setenv("SLOPMEISTER_SESSION_WORKSPACE", str(workspace))
    monkeypatch.delenv("SLOPMEISTER_PHONE_SESSION", raising=False)
    launch_identity.write(workspace, (workspace.name, "codex", thread))
    monkeypatch.setenv(secret_run.MARK, "1")
    monkeypatch.setenv("PATH", str(real))
    for name in (secret_run.ROUTE, secret_run.INSIDE, secret_run.TOKEN):
        monkeypatch.delenv(name, raising=False)
    monkeypatch.setattr("sys.argv", ["/elsewhere/op"])
    calls = []
    monkeypatch.setattr(os, "execve", lambda binary, argv, env: calls.append((argv, env)))
    monkeypatch.setattr(os, "execvpe", lambda name, argv, env: calls.append((argv, env)))
    # A test that reaches Home Assistant unasked fails loudly instead of waiting.
    monkeypatch.setattr(secret_approval, "ask", lambda *a: pytest.fail("asked Home Assistant"))
    return calls


@pytest.fixture
def profiles(tmp_path, monkeypatch):
    """Profiles, runtime folders and states inside the test folder, with no operator profile."""
    monkeypatch.setattr(browser_runtime, "TEMP_ROOT", tmp_path)
    monkeypatch.setattr(state, "TEMP_ROOT", tmp_path)
    monkeypatch.setattr(state, "PROFILES", tmp_path / "profiles")
    monkeypatch.setattr(state, "RUNTIME", tmp_path / "sm-browser")
    monkeypatch.setattr(state, "OPERATOR_PROFILE", {})
    # Linux behavior on every host, a Mac test sets its own platform.
    monkeypatch.setattr(state.sys, "platform", "linux")
    return tmp_path / "profiles"


@pytest.fixture
def root(tmp_path, profiles):
    """A started state of the profile "test" whose own tab is the Chrome target T1."""
    path = tmp_path / "slopmeister-browser-test"
    path.mkdir(mode=0o700)
    record = {"worktree": str(tmp_path), "profile": "test", "own": "T1", "filtered": True}
    browser_runtime.save(path, record)
    return path


@pytest.fixture
def chrome(profiles, monkeypatch, tmp_path):
    """Record page tool, systemd and helper calls instead of starting Node or Chrome."""
    entry = tmp_path / "playwright-cli.js"
    entry.write_text("")
    monkeypatch.setattr(browser_runtime, "PAGE_ENTRY", entry)
    monkeypatch.setattr(browser_runtime, "node", lambda: tmp_path / "node")
    fake = Chrome()
    monkeypatch.setattr(browser_runtime, "request", fake.request)
    monkeypatch.setattr(browser_runtime.subprocess, "run", fake.run)
    monkeypatch.setenv(state.WORKSPACE, str(tmp_path))
    # The test host may itself have a desktop with no monitor.
    monkeypatch.setattr(browser_display, "monitorless", lambda: False)
    return fake
