"""Saved destinations, complete provider history and incomplete-result recovery."""

import json
from pathlib import Path
from types import SimpleNamespace

import pytest

from slopmeister.session import ci_rerun
from slopmeister.session.ci_rerun_common import MAX_NAME, Context, Job, Run, pages, remote


@pytest.mark.parametrize(
    "url,expected",
    [
        ("git@github.com:example/project.git", ("github", "github.com", "example/project")),
        (
            "https://gitlab.example.invalid/group/project.git",
            ("gitlab", "gitlab.example.invalid", "group/project"),
        ),
        (
            "git@ssh.dev.azure.com:v3/org/project/repo",
            ("azure", "dev.azure.com", "org/project/repo"),
        ),
        (
            "https://org.visualstudio.com/project/_git/repo",
            ("azure", "dev.azure.com", "org/project/repo"),
        ),
    ],
)
def test_remote_infers_provider_without_caller_override(url, expected):
    assert remote(url) == expected


@pytest.mark.parametrize(
    "url",
    [
        "https://token@github.com/example/project",
        "file:///tmp/repo",
        "https://github.com/example/../other",
        "https://github.com/example/%2e%2e",
        "https://github.com/example/a%2fb",
        "https://github.com/example/project?other=true",
    ],
)
def test_remote_rejects_credentials_and_path_injection(url):
    with pytest.raises(ValueError, match="unsupported repository remote"):
        remote(url)


def test_pagination_reads_later_history_before_a_retry_decision():
    calls = []

    def fetch(endpoint):
        calls.append(endpoint)
        return [dict(id=1)] * 100 if endpoint.endswith("&page=1") else [dict(id=2, retried=True)]

    result = pages(fetch, "projects/1/jobs?include_retried=true")
    assert result[-1] == dict(id=2, retried=True)
    assert len(calls) == 2 and "page=2" in calls[-1]


def test_incomplete_rerun_prints_read_only_followup_without_another_write(monkeypatch, capsys):
    initial = Run("https://ci.example.invalid/run/7", "failed", True, 1, (), {})
    writes = []
    service = SimpleNamespace(
        read=lambda *args: initial,
        retry=lambda *args: writes.append(7),
        status=lambda *args: ["gh", "run", "view", "7"],
    )
    monkeypatch.setattr(ci_rerun, "provider", lambda name: service)
    monkeypatch.setattr(ci_rerun.time, "monotonic", lambda: 100)
    ctx = Context(Path("."), "task", "a" * 40, "github", "github.com", "e/p", 101)
    with pytest.raises(ValueError, match="incomplete"):
        ci_rerun.execute(ctx, 7)
    assert writes == [7]
    assert '"status_command": "gh run view 7"' in capsys.readouterr().out


def flaky_lines(capsys, provider, jobs, monkeypatch=None, first=None):
    ctx = Context(Path("."), "task", "a" * 40, provider, "ci.example.invalid", "e/p", 101)
    if first is not None:
        monkeypatch.setattr(ci_rerun.github, "failed_tests", lambda *args: (first, set()))
    ci_rerun.flakes(ctx, 7, Run("https://ci.example.invalid/run/7", "failed", True, 2, jobs, {}))
    return [json.loads(line) for line in capsys.readouterr().out.splitlines()]


def test_a_job_name_of_the_tested_branch_reaches_the_flaky_line_with_a_bounded_length(capsys):
    lines = flaky_lines(capsys, "azure", (Job("1", "x" * 5000, "succeeded", 2, {}),))
    assert [(len(line["flaky"]), len(line["job"])) for line in lines] == [(MAX_NAME, MAX_NAME)]


def test_a_coding_fault_in_the_first_attempt_fails_status(tmp_path, monkeypatch, capsys):
    """A bad provider read may be unread, but a coding fault must fail the command."""
    ctx = Context(tmp_path, "task", "a" * 40, "github", "github.com", "e/p", 101)
    jobs = (Job("1", "check", "success", 2, {}),)
    run = Run("https://ci.example.invalid/run/7", "success", True, 2, jobs, {})

    def broken_read(_ctx, endpoint):
        assert "/attempts/1/jobs?" in endpoint
        raise KeyError("coding fault")

    monkeypatch.setattr(ci_rerun.common, "context", lambda _: (ctx, tmp_path))
    monkeypatch.setattr(ci_rerun.github, "read", lambda *_: run)
    monkeypatch.setattr(ci_rerun.github, "api", broken_read)
    assert ci_rerun.main(["--status", "--run", "7"]) == 1
    out, err = capsys.readouterr()
    assert "CI RERUN BLOCKED: 'coding fault'" in err
    assert "flaky_unread" not in out


def test_a_job_that_failed_again_is_not_flaky_because_another_job_has_its_name(monkeypatch, capsys):
    jobs = (Job("1", "same", "failure", 2, {}), Job("2", "same", "success", 1, {}))
    first = {"same": ["tests/t.py::test_failed_again"]}
    assert flaky_lines(capsys, "github", jobs, monkeypatch, first) == []
    jobs = (Job("1", "same", "success", 2, {}), Job("2", "same", "success", 1, {}))
    assert [line["flaky"] for line in flaky_lines(capsys, "github", jobs, monkeypatch, first)] == [
        "tests/t.py::test_failed_again"
    ]
