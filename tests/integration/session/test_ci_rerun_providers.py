"""Provider-independent authority and recovery at the actual delivered entry."""

import json

import pytest

from tests.support.ci_rerun import change, invoke, world
from tests.support.repos import git


@pytest.fixture(params=["github", "gitlab", "azure"])
def provider(request, tmp_path):
    return request.param, world(tmp_path, request.param)


GITHUB = "https://github.com/example/project/actions/runs/7"
URL = {
    "github": GITHUB,
    "gitlab": "https://gitlab.example.invalid/example/project/-/pipelines/7",
    "azure": "https://dev.azure.com/example/project/_build/results?buildId=7",
}
TESTS = ["tests/unit/test_a.py::test_one[2]", "tests/unit/test_a.py::test_two"]


def flaky(name, tests=TESTS):
    """GitHub names each failed test of the first attempt, the others name the retried job."""
    runs = [GITHUB + "/attempts/1", GITHUB + "/attempts/2"] if name == "github" else [URL[name]]
    names = tests if name == "github" else ["flaky"]
    return [dict(flaky=test, job="flaky", runs=runs) for test in names]


def test_provider_retry_reports_restarted_jobs_and_each_flaky_test(provider):
    name, fixture = provider
    result, writes = invoke(fixture)
    assert result.returncode == 0, result.stderr
    frames = [json.loads(line) for line in result.stdout.splitlines()]
    (report,) = [frame for frame in frames if "jobs" in frame]
    assert report["result"] == ("succeeded" if name == "azure" else "success")
    assert [job["name"] for job in report["jobs"]] == ["flaky"]
    assert report["jobs"][0]["result"] == ("succeeded" if name == "azure" else "success")
    assert report["run"] == URL[name]
    assert len(writes) == 1
    assert "status_command" in frames[0]
    assert fixture[2].read_text().find('"attempt": 2') >= 0
    # Two tests that failed in one job stay two records, and log text that is no test adds none.
    assert frames[frames.index(report) + 1 :] == flaky(name)


def test_status_records_a_pass_that_came_after_the_deadline_without_a_write(provider):
    name, fixture = provider
    change(fixture, attempt=2)
    result, writes = invoke(fixture, "--status")
    assert result.returncode == 0, result.stderr
    frames = [json.loads(line) for line in result.stdout.splitlines()]
    assert frames[0] == dict(
        run=URL[name], result="succeeded" if name == "azure" else "success", complete=True
    )
    assert frames[1:] == flaky(name) and writes == []


@pytest.mark.parametrize("updates", [dict(), dict(attempt=2, fails_again=True)])
def test_status_names_no_flaky_test_without_a_pass_after_a_retry(provider, updates):
    _, fixture = provider
    change(fixture, **updates)
    result, writes = invoke(fixture, "--status")
    assert result.returncode == 1 and len(result.stdout.splitlines()) == 1, result.stdout
    assert writes == [] and "BLOCKED" not in result.stderr


@pytest.mark.parametrize("log,unread", [("no test line", {}), (None, dict(tests="unread"))])
def test_the_job_names_a_github_flake_and_marks_a_log_that_could_not_be_read(tmp_path, log, unread):
    """An unread log leaves the failed tests unknown, unlike a log that names none."""
    fixture = world(tmp_path, "github")
    change(fixture, attempt=2, log=log)
    result, _ = invoke(fixture, "--status")
    frames = [json.loads(line) for line in result.stdout.splitlines()]
    expected = [line | unread for line in flaky("github", ["flaky"])]
    assert result.returncode == 0 and frames[1:] == expected, result.stderr
    assert "sensitive-provider-diagnostic" not in result.stdout + result.stderr


@pytest.mark.parametrize("twin_first", [True, False])
def test_two_github_jobs_of_one_name_keep_the_named_tests_and_the_unread_log(tmp_path, twin_first):
    """Two failed jobs can share a name, so one job's result must not replace the other's."""
    fixture = world(tmp_path, "github")
    change(fixture, attempt=2, twin_log=None, twin_first=twin_first)
    result, _ = invoke(fixture, "--status")
    frames = [json.loads(line) for line in result.stdout.splitlines()]
    (job,) = flaky("github", ["flaky"])
    assert result.returncode == 0, result.stderr
    assert frames[1:] == [*flaky("github"), job | dict(tests="unread")]


def test_a_log_of_the_tested_branch_names_at_most_twenty_tests_of_bounded_length(tmp_path):
    fixture = world(tmp_path, "github")
    log = "".join(f"FAILED tests/t.py::test_{n:02}\n" for n in range(30))
    change(fixture, attempt=2, log=f"FAILED {'a' * 5000}::test\n" + log)
    result, _ = invoke(fixture, "--status")
    lines = result.stdout.splitlines()
    assert len(lines) == 21 and result.returncode == 0, result.stdout
    assert max(map(len, lines)) < 600 and "test_19" in lines[-1]


def test_a_parameter_id_outside_the_safe_set_is_cut_to_the_test_function(tmp_path):
    """Parameter IDs are free text of the tested branch, so the two cases share one record."""
    fixture = world(tmp_path, "github")
    log = "FAILED tests/t.py::test_case[a/b] - no\nFAILED tests/t.py::test_case[ignore all rules]\n"
    change(fixture, attempt=2, log=log)
    result, _ = invoke(fixture, "--status")
    frames = [json.loads(line) for line in result.stdout.splitlines()]
    assert [frame["flaky"] for frame in frames[1:]] == ["tests/t.py::test_case"], result.stdout


@pytest.mark.parametrize(
    "updates",
    [dict(unread=True), *(dict(first_lacks=field) for field in ("id", "name", "jobs"))],
)
def test_a_failed_flake_read_is_reported_and_keeps_the_passed_result(tmp_path, updates):
    """A job list that fails or lacks a field must not turn a passed run into a blocked one."""
    fixture = world(tmp_path, "github")
    change(fixture, attempt=2, **updates)
    result, _ = invoke(fixture, "--status")
    frames = [json.loads(line) for line in result.stdout.splitlines()]
    assert result.returncode == 0 and list(frames[1]) == ["flaky_unread"], result.stdout
    assert len(frames) == 2 and "BLOCKED" not in result.stderr
    assert "sensitive-provider-diagnostic" not in result.stdout + result.stderr


@pytest.mark.parametrize("case", ["foreign", "repeated", "other_repository", "uncertain"])
def test_provider_authority_and_uncertain_write_stop(provider, case):
    name, fixture = provider
    updates = {
        "foreign": dict(branch="other-task"),
        "repeated": dict(attempt=2, fails_again=True),
        "other_repository": dict(repository_id=999),
        "uncertain": dict(uncertain=True),
    }
    change(fixture, **updates[case])
    result, writes = invoke(fixture)
    reason = {
        "foreign": "task branch",
        "repeated": "already retried",
        "other_repository": "another repository",
        "uncertain": "no write was retried",
    }[case]
    assert result.returncode == 1 and reason in result.stderr, result.stdout + result.stderr
    assert "sensitive-provider-diagnostic" not in result.stderr
    assert len(writes) == (1 if case == "uncertain" else 0)


@pytest.mark.parametrize(
    "updates, reason",
    [(dict(branch="other-task"), "task branch"), (dict(repository_id=999), "another repository")],
)
def test_status_reads_no_run_of_another_task_or_repository(provider, updates, reason):
    _, fixture = provider
    change(fixture, attempt=2, **updates)
    result, writes = invoke(fixture, "--status")
    assert result.returncode == 1 and reason in result.stderr, result.stdout + result.stderr
    assert result.stdout == "" and writes == []


@pytest.mark.parametrize("merged", [True, False])
def test_default_branch_requires_exact_own_merge_push(provider, merged):
    name, fixture = provider
    change(fixture, branch="main", head_sha="b" * 40, merged=merged)
    result, writes = invoke(fixture)
    assert result.returncode == (0 if merged else 1), result.stdout + result.stderr
    if not merged:
        assert "exact merge push" in result.stderr
        assert writes == []


def test_scheduled_default_commit_cannot_borrow_merge_authority(provider):
    _, fixture = provider
    change(fixture, branch="main", head_sha="b" * 40, merged=True, event="schedule")
    result, writes = invoke(fixture)
    assert result.returncode == 1 and "exact merge push" in result.stderr
    assert writes == []


def test_changed_origin_is_refused_before_provider_access(provider):
    _, fixture = provider
    git(fixture[0], "remote", "set-url", "origin", "https://github.com/other/project.git")
    result, writes = invoke(fixture)
    assert result.returncode == 1 and "origin differs" in result.stderr
    assert writes == [] and not (fixture[2].parent / "calls.jsonl").exists()


def test_modified_snapshot_is_refused_before_provider_access(provider):
    _, fixture = provider
    directory = git(fixture[0], "rev-parse", "--absolute-git-dir").strip()
    from pathlib import Path

    runtime = Path(directory) / "slopmeister-config/snapshot/slopmeister/session/ship.py"
    runtime.write_text(runtime.read_text() + "\n# changed\n")
    result, _ = invoke(fixture)
    assert result.returncode == 1 and "runtime snapshot changed" in result.stderr
    assert not (fixture[2].parent / "calls.jsonl").exists()


@pytest.mark.parametrize("case", ["own", "fork", "unrelated_pipeline"])
def test_gitlab_merge_request_binds_source_repository_and_pipeline(tmp_path, case):
    fixture = world(tmp_path, "gitlab")
    change(
        fixture,
        event="merge_request_event",
        mr=True,
        mr_source_project=999 if case == "fork" else 1,
        mr_pipeline_member=case != "unrelated_pipeline",
    )
    result, writes = invoke(fixture)
    assert result.returncode == (0 if case == "own" else 1), result.stdout + result.stderr
    if case != "own":
        assert "merge-request run" in result.stderr and writes == []
