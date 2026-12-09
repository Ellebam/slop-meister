from pathlib import Path
import shlex
import subprocess
import sys

import pytest

from slopmeister.workstation.host import PYTHONS
from tests.integration.vault import subprocess_env
from tests.support.repos import GIT_ENV
from tests.support.workstation import machine, workstation

ROOT = Path(__file__).resolve().parents[2]
COMMAND = [str(ROOT / "bin/slopmeister"), "vault"]


def run(*args: str, env: dict[str, str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(COMMAND + list(args), env=env, capture_output=True, text=True)


def vaultgit(env: dict[str, str], *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [
            "git",
            f"--git-dir={env['VAULT_GIT_DIR']}",
            f"--work-tree={env['SLOPMEISTER_VAULT']}",
            *args,
        ],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )


def pin_runtime_python(home: Path, python: str = sys.executable) -> None:
    """Bind only the disposable installed copy to the test runner's known interpreter."""
    entry = home / ".vault-git/bin/slopmeister-vault"
    source = entry.read_text()
    fixed = "for python in " + " ".join(PYTHONS) + "; do"
    assert source.count(fixed) == 1
    entry.write_text(source.replace(fixed, f"for python in {shlex.quote(python)}; do"))


def vault_host(
    root: Path, alias: str | None = None, linked: Path | None = None
) -> tuple[dict[str, str], Path]:
    """One installed machine. A linked vault lives in a Drive folder, as on a Mac."""
    root.mkdir(parents=True, exist_ok=True)
    home, binaries = machine(root)
    assert workstation(home, binaries, "install", "--all").returncode == 0
    pin_runtime_python(home)
    vault = home / ".slopmeister/vault"
    git_dir = home / ".vault-git/obsidian.git"
    if linked is None:
        (vault / "_system").mkdir(parents=True)
        (vault / "_system/start.md").write_text("# Fixture\n")
    else:
        vault.parent.mkdir(parents=True, exist_ok=True)
        vault.symlink_to(linked, target_is_directory=True)
    if alias is not None:
        (home / ".config/slopmeister").mkdir(parents=True, exist_ok=True)
        (home / ".config/slopmeister/host").write_text(f"{alias}\n")
    env = subprocess_env() | {
        **GIT_ENV,
        "HOME": str(home),
        "SLOPMEISTER_VAULT": str(vault),
        "VAULT_GIT_DIR": str(git_dir),
        "SLOPMEISTER_VAULT_LOCKED": "1",
    }
    result = run("init", env=env)
    assert result.returncode == 0, result.stderr
    env["VAULTGIT"] = str(home / ".vault-git/bin/vaultgit")
    return env, vault


@pytest.fixture
def repository(tmp_path: Path) -> tuple[dict[str, str], Path]:
    return vault_host(tmp_path)
