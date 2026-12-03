"""A forgotten HOME setup cannot commit synthetic data into an inherited vault."""

import json
from pathlib import Path
import shutil
import subprocess
import sys

from tests.support.vault_repository import repository as repository
from tests.support.vault_repository import vaultgit

ROOT = Path(__file__).resolve().parents[2]
OVERRIDES = (
    "VAULT_LOCK",
    "SLOPMEISTER_VAULT_LAUNCHER",
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "XDG_CONFIG_HOME",
    "XDG_STATE_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
)
PYTEST = (
    "-m",
    "pytest",
    "-q",
    "-n",
    "0",
    "-o",
    "markers=unit\nintegration\nnative\nlive\nreal_home",
)
PROBE = """
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

from slopmeister.vault.runtime import repository
from tests.support.vault_repository import pin_runtime_python

ROOT = Path(os.environ["ISOLATION_SOURCE"])
OUTPUT = Path(os.environ["ISOLATION_OUTPUT"])


def test_commit_without_environment_setup(tmp_path):
    home = Path.home()
    assert home.is_relative_to(Path(os.environ["ISOLATION_TEMP"])), "inherited outer HOME"
    assert not home.is_relative_to(tmp_path)
    vault = repository.vault_path()
    assert vault == home / ".slopmeister/vault"
    assert repository.git_path() == home / ".vault-git/obsidian.git"
    assert not any(os.environ.get(name) for name in (
        "CODEX_HOME", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME", "XDG_STATE_HOME",
        "XDG_DATA_HOME", "XDG_CACHE_HOME", "VAULTGIT", "VAULT_LOCK",
        "SLOPMEISTER_VAULT_LAUNCHER", "SLOPMEISTER_VAULT_LOCKED",
    ))
    assert Path(shutil.which("slopmeister-vault")).is_relative_to(home), (
        "inherited outer vault launcher"
    )
    helpers = home / ".vault-git/bin"
    helpers.mkdir(parents=True)
    for name in ("slopmeister-vault", "vaultgit", "vault-lock.py"):
        shutil.copy2(ROOT / "plots/vault/bin" / name, helpers / name)
        (helpers / name).chmod(0o700)
    shutil.copytree(ROOT / "slopmeister/vault/runtime", home / ".vault-git/lib/slopmeister_vault")
    pin_runtime_python(home)
    # CI supplies Python outside the fixed workstation paths.
    (home / ".local/bin/slopmeister-vault").write_bytes(
        (helpers / "slopmeister-vault").read_bytes()
    )
    (vault / "_system").mkdir(parents=True)
    (vault / "_system/start.md").write_text("baseline\\n")
    subprocess.run(["slopmeister-vault", "init"], check=True)
    (vault / "fixture.md").write_text("synthetic note\\n")
    subprocess.run(
        ["slopmeister-vault", "commit", "Record synthetic note", "--", "fixture.md"], check=True
    )
    committed = subprocess.check_output(
        [str(helpers / "vaultgit"), "show", "HEAD:fixture.md"], text=True
    )
    assert committed == "synthetic note\\n"
    child = subprocess.check_output(
        [sys.executable, "-c", "from pathlib import Path; print(Path.home())"], text=True
    )
    assert child.strip() == str(home)
    (OUTPUT / "first.json").write_text(json.dumps(str(home)))


def test_next_test_has_no_previous_note(tmp_path):
    home = Path.home()
    assert home.is_relative_to(Path(os.environ["ISOLATION_TEMP"])), "inherited outer HOME"
    assert not home.is_relative_to(tmp_path)
    assert not (home / ".slopmeister/vault/fixture.md").exists()
    (OUTPUT / "second.json").write_text(json.dumps(str(home)))
"""
LIVE_PROBE = """
import os
from pathlib import Path

import pytest

pytestmark = pytest.mark.real_home


def test_declared_live_exception_keeps_the_outer_home():
    assert str(Path.home()) == os.environ["ISOLATION_OUTER_HOME"]
    assert os.environ["SLOPMEISTER_VAULT"] == os.environ["ISOLATION_OUTER_VAULT"]
"""
RESTORATION = """

import os

_inherited_paths = {key: os.environ.get(key) for key in (
    "HOME", "PATH", "SLOPMEISTER_VAULT", "VAULT_GIT_DIR", "VAULTGIT", "CODEX_HOME",
    "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME",
)}


def pytest_sessionfinish(session, exitstatus):
    assert {key: os.environ.get(key) for key in _inherited_paths} == _inherited_paths
"""


def test_unconfigured_tests_commit_only_in_fresh_homes_and_restore_inherited_paths(
    tmp_path, repository
):
    env, vault = repository
    before = vaultgit(env, "rev-parse", "HEAD").stdout
    suite, output, temporary = (tmp_path / name for name in ("suite", "output", "temporary"))
    output.mkdir()
    _write_suite(suite)
    result = _run_suite(tmp_path, env)
    assert result.returncode == 0, result.stdout + result.stderr
    homes = [json.loads((output / name).read_text()) for name in ("first.json", "second.json")]
    assert homes[0] != homes[1]
    assert vaultgit(env, "rev-parse", "HEAD").stdout == before
    assert vaultgit(env, "status", "--porcelain").stdout == ""
    assert not (vault / "fixture.md").exists()


def _run_suite(root, env):
    suite, output, temporary = (root / name for name in ("suite", "output", "temporary"))
    inherited = dict(
        env,
        PYTHONPATH=str(ROOT),
        PATH=str(Path(env["HOME"]) / ".local/bin") + ":" + env["PATH"],
        ISOLATION_SOURCE=str(ROOT),
        ISOLATION_OUTPUT=str(output),
        ISOLATION_TEMP=str(temporary),
        ISOLATION_OUTER_HOME=env["HOME"],
        ISOLATION_OUTER_VAULT=env["SLOPMEISTER_VAULT"],
    )
    for name in OVERRIDES:
        inherited[name] = str(Path(env["HOME"]) / name)
    return subprocess.run(
        [sys.executable, *PYTEST, f"--basetemp={temporary}", "tests/integration", "tests/live"],
        cwd=suite,
        env=inherited,
        capture_output=True,
        text=True,
        timeout=40,
    )


def _write_suite(suite):
    tests = suite / "tests"
    (tests / "integration").mkdir(parents=True)
    (tests / "live").mkdir()
    shutil.copy2(ROOT / "pyproject.toml", suite / "pyproject.toml")
    launcher = suite / "plots/vault/bin/slopmeister-vault"
    launcher.parent.mkdir(parents=True)
    shutil.copy2(ROOT / "plots/vault/bin/slopmeister-vault", launcher)
    guard = ROOT / "tests/support/live_board"
    ignore = shutil.ignore_patterns("__pycache__")
    shutil.copytree(guard, tests / "support/live_board", ignore=ignore)
    (tests / "conftest.py").write_text((ROOT / "tests/conftest.py").read_text() + RESTORATION)
    (tests / "integration/test_probe.py").write_text(PROBE)
    (tests / "live/test_exception.py").write_text(LIVE_PROBE)
