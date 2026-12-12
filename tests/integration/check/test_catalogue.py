"""The catalogue selects each declared check in the correct execution layer."""

from pathlib import Path
import re
import subprocess
import sys

import pytest

from slopmeister.check import catalogue, cli
from slopmeister.errors import UsageError

PORTABLE_IDS = (
    "render ruff format typecheck vulture shellcheck quality pytest-unit pytest-integration"
)


PORTABLE = set(PORTABLE_IDS.split())


def test_ci_catalogue_contains_portable_additions_without_native_or_live_jobs():
    checks = catalogue.catalogue(catalogue.Selection(layer="portable"))
    argv = "\n".join(" ".join(item.argv) for item in checks if item.id != "shellcheck")
    assert {item.id for item in checks} == PORTABLE
    for layer in ("tests/unit", "tests/integration"):
        assert layer in argv


def test_native_catalogue_runs_drift_without_a_vault_argument():
    drift = [item for item in catalogue.catalogue() if item.id == "drift"]
    assert len(drift) == 1
    assert drift[0].argv == ("bin/slopmeister", "workstation", "drift")
    assert drift[0].layer == "native" and drift[0].phase == "last"


# The task each CI job runs, and the check selection that task passes, see taskfiles/check.yml.
CI_TASKS = {
    "lint": "--kind lint",
    "quality": "--kind quality",
    "test:portable": "--layer portable --kind tests",
}


def ci_parts() -> dict[str, list[str]]:
    """The checks the command itself lists, so a flag the command drops shows here."""
    root = Path(__file__).resolve().parents[3]
    workflow = (root / ".github/workflows/check.yml").read_text()
    tasks = (root / "taskfiles/check.yml").read_text()
    listed = {}
    for task, flags in CI_TASKS.items():
        assert re.search(rf"run: task {re.escape(task)} -- --report", workflow), task
        assert f"bin/slopmeister check {flags} {{{{.CLI_ARGS}}}}" in tasks, task
        command = [str(root / "bin/slopmeister"), "check", "--ci", "--list", *flags.split()]
        lines = subprocess.run(command, cwd=root, capture_output=True, text=True, check=True)
        listed[task] = [line.split()[3] for line in lines.stdout.splitlines()]
    return listed


def selection_of(flags: list[str]) -> catalogue.Selection:
    args = cli.parse(["--ci", *flags])
    return catalogue.Selection(args.layer, args.kind, frozenset(args.skip), args.shard)


def test_the_ci_jobs_run_every_portable_check_exactly_once():
    """A check that no job selects would pass every pull request without running."""
    parts = ci_parts()
    assert sorted(sum(parts.values(), [])) == sorted(PORTABLE)


def test_skip_refuses_a_name_that_is_no_check():
    """A misspelt name would otherwise run the check the workflow meant to leave out."""
    with pytest.raises(UsageError, match="--skip names no check: pytest-integrations"):
        catalogue.catalogue(selection_of(["--skip", "pytest-integrations"]))


def test_cleanup_refuses_a_skip_it_would_never_check():
    with pytest.raises(UsageError, match="--clean runs no check"):
        cli.parse(["--clean", "--skip", "pytest-integrations"])


PROCESS_CALLS = {
    "process": "subprocess.run([sys.executable, '-c', 'pass'], check=True)",
    "shell": "os.system('true')",
    "forkpty": (
        "pid, fd = os.forkpty()\n    if pid == 0: os._exit(0)\n"
        "    os.waitpid(pid, 0)\n    os.close(fd)"
    ),
    "multiprocessing": (
        "child = multiprocessing.Process(target=os.getpid)\n"
        "    child.start()\n    child.join(5)\n    assert child.exitcode == 0"
    ),
    "early-popen": "Popen([sys.executable, '-c', 'pass'], cwd='.').wait()",
    "fake": (
        "monkeypatch.setattr(subprocess, 'run', lambda *a: 7)\n    assert subprocess.run([]) == 7"
    ),
}


@pytest.mark.parametrize("mode", PROCESS_CALLS)
def test_unit_layer_refuses_real_processes_but_accepts_fakes(tmp_path, mode):
    root = Path(__file__).resolve().parents[3]
    (tmp_path / "conftest.py").write_bytes((root / "tests/unit/conftest.py").read_bytes())
    script = (
        "import multiprocessing, os, subprocess, sys\nfrom subprocess import Popen\n"
        "def test_boundary(monkeypatch):\n    " + PROCESS_CALLS[mode]
    )
    (tmp_path / "test_boundary.py").write_text(script + "\n")
    done = subprocess.run(
        [sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", str(tmp_path)],
        cwd=tmp_path,
        capture_output=True,
        text=True,
        timeout=20,
    )
    assert done.returncode == (0 if mode == "fake" else 1), done.stdout + done.stderr
    assert (
        "1 passed" if mode == "fake" else "unit test attempted to launch a process"
    ) in done.stdout


@pytest.mark.parametrize("phase", ["setup", "call", "teardown"])
def test_unit_layer_fails_a_finished_phase_that_waited(tmp_path, phase):
    """Measured: 22 unit tests each waited 5 s for a thread that never stopped, and all passed."""
    root = Path(__file__).resolve().parents[3]
    (tmp_path / "conftest.py").write_bytes((root / "tests/unit/conftest.py").read_bytes())
    wait = {
        name: "time.sleep(0.2)" if name == phase else "pass"
        for name in ("setup", "call", "teardown")
    }
    script = (
        "import time\nimport pytest\nimport conftest\n"
        "conftest.PHASE_LIMIT_SECONDS = 0.1\n"
        f"@pytest.fixture\ndef around():\n    {wait['setup']}\n    yield\n"
        f"    {wait['teardown']}\n"
        f"def test_waits(around):\n    {wait['call']}\n"
        "def test_quick():\n    pass\n"
    )
    (tmp_path / "test_phase.py").write_text(script)
    done = subprocess.run(
        [sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", str(tmp_path)],
        cwd=tmp_path,
        capture_output=True,
        text=True,
        timeout=20,
    )
    assert done.returncode == 1, done.stdout + done.stderr
    assert re.search(rf"unit test {phase} took \d+\.\d s, over the 0\.1 s limit", done.stdout)
    assert "a join, sleep or timeout in the test support" in done.stdout
    flagged = [line for line in done.stdout.splitlines() if line.startswith(("FAILED", "ERROR"))]
    assert len(flagged) == 1 and "test_phase.py::test_waits" in flagged[0]


def test_ci_shards_cover_each_integration_file_once_and_prove_the_merge_gate():
    root = Path(__file__).resolve().parents[3]
    workflow = (root / ".github/workflows/check.yml").read_text()
    assert "selection: --skip pytest-integration\n" in workflow
    shards = re.findall(
        r"part: (integration-\d+)\s+selection: --skip pytest-unit --shard (\d+)/(\d+)", workflow
    )
    assert shards and "ci-evidence/tests.json ${{ matrix.selection }}" in workflow
    files = []
    for part, index, total in shards:
        targets = catalogue.shard_targets(root, "integration", (int(index), int(total)))
        for target in targets:
            path = root / target
            selected = [path] if path.is_file() else list(path.rglob("test_*.py"))
            if root / "tests/integration/render/test_merge_gate.py" in selected:
                assert f"if: matrix.part == '{part}'" in workflow
            files.extend(selected)
    assert sorted(files) == sorted((root / "tests/integration").rglob("test_*.py"))
