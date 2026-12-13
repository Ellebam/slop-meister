"""The installed vault runtime and vaultgit under a scratch home. Nothing live is touched."""

import os
from pathlib import Path
import subprocess
import sys

import pytest

from tests.support.fakes import fake_binary
from tests.support.repos import GIT_ENV
from tests.support.vault_repository import pin_runtime_python
from tests.support.workstation import ROOT, machine, results, workstation

VAULT_RUNTIME_FILES = (
    "__init__.py",
    "__main__.py",
    "repository.py",
    "initialization.py",
    "environment.py",
    "links.py",
    "lint.py",
    "conflicts.py",
    "obsidian.py",
    "exclude",
)


def test_installed_vault_runtime_uses_exact_snapshot_and_safe_python_command(tmp_path):
    home, bin_dir = machine(tmp_path)
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    for name in ("python3", "python3.14"):
        (bin_dir / name).unlink(missing_ok=True)
        fake_binary(bin_dir, name, "echo intercepted >&2; exit 91")
    launcher = home / ".vault-git/bin/slopmeister-vault"
    assert 'exec "$python" -I -c ' in launcher.read_text()
    pin_runtime_python(home)
    hostile = tmp_path / "hostile"
    (hostile / "slopmeister_vault").mkdir(parents=True)
    (hostile / "slopmeister_vault/__main__.py").write_text("print('hostile package')\n")
    (hostile / "argparse.py").write_text("raise RuntimeError('hostile argparse')\n")
    (hostile / "startup").write_text("echo hostile shell >&2; exit 91\n")
    result = subprocess.run(
        [str(launcher), "--help"],
        cwd=hostile,
        env={
            **os.environ,
            "HOME": str(home),
            "PATH": str(bin_dir),
            "PYTHONPATH": str(hostile),
        },
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0 and "hostile" not in result.stdout + result.stderr


def test_installed_runtime_copies_every_required_module(tmp_path):
    home, bin_dir = machine(tmp_path)
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    installed = home / ".vault-git/lib/slopmeister_vault"
    for name in VAULT_RUNTIME_FILES:
        assert (installed / name).read_bytes() == (
            ROOT / "slopmeister/vault/runtime" / name
        ).read_bytes()


def test_named_vault_command_remains_on_path_for_the_operator(tmp_path):
    """The operator keeps the bare command while automatic approval binds the installed path."""
    home, bin_dir = machine(tmp_path)
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    on_path = home / ".local/bin/slopmeister-vault"
    assert on_path.read_bytes() == (ROOT / "plots/vault/bin/slopmeister-vault").read_bytes()
    assert os.access(on_path, os.X_OK)


def linked_vault(tmp_path: Path, home: Path) -> Path:
    """A synced folder with a space in its path, reached through the one per-machine link."""
    vault = tmp_path / "My Drive/obsidian"
    (vault / "_system").mkdir(parents=True)
    (vault / "_system/start.md").write_text("# Start\n")
    (home / ".slopmeister").mkdir(exist_ok=True)
    (home / ".slopmeister/vault").symlink_to(vault)
    return vault


def runtime_env(home: Path, bin_dir: Path) -> dict[str, str]:
    env = {**os.environ, **GIT_ENV, "HOME": str(home), "PATH": f"{bin_dir}:/usr/bin:/bin"}
    for name in ("SLOPMEISTER_VAULT", "VAULT_GIT_DIR", "VAULTGIT", "GIT_PAGER"):
        env.pop(name, None)
    return env


def _configuration_attack(root, attack, env, probe):
    hooks = root / "hooks"
    hooks.mkdir()
    (hooks / "pre-commit").write_bytes(probe.read_bytes())
    (hooks / "pre-commit").chmod(0o700)
    env.update(
        GIT_CONFIG_COUNT="1", GIT_CONFIG_KEY_0="core.hooksPath", GIT_CONFIG_VALUE_0=str(hooks)
    )


def _attack(root, attack, env):
    marker, probe = root / "injected-code-ran", root / "probe"
    content = f"from pathlib import Path\nPath({str(marker)!r}).touch()\n"
    probe.write_text(f"#!{sys.executable}\n" + content)
    probe.chmod(0o700)
    match attack:
        case "VAULTGIT" | "VAULT_LOCK":
            env[attack] = str(probe)
        case "HOME":
            package = root / "hostile/.vault-git/lib/slopmeister_vault"
            package.mkdir(parents=True)
            (package / "__init__.py").write_text(content)
            env["HOME"] = str(root / "hostile")
        case "PYTHONUSERBASE":
            site = root / "userbase/lib/python3.14/site-packages"
            site.mkdir(parents=True)
            (site / "probe.pth").write_text(
                f"import pathlib; pathlib.Path({str(marker)!r}).touch()\n"
            )
            env[attack] = str(root / "userbase")
        case "BASH_ENV":
            startup = root / "startup.sh"
            startup.write_text(f'touch "{marker}"\n')
            env[attack] = str(startup)
        case "GIT_PAGER" | "PAGER":
            env[attack] = str(probe)
        case _:
            _configuration_attack(root, attack, env, probe)
    return marker


@pytest.fixture
def terminal():
    master, slave = os.openpty()
    try:
        yield slave
    finally:
        os.close(master)
        os.close(slave)


@pytest.mark.parametrize(
    "attack",
    [
        "HOME",
        "BASH_ENV",
        "GIT_CONFIG",
        "PYTHONUSERBASE",
        "GIT_PAGER",
        "PAGER",
    ],
)
def test_installed_named_commit_cannot_select_code_through_environment(tmp_path, attack, terminal):
    home, bin_dir = machine(tmp_path)
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    pin_runtime_python(home)
    vault = linked_vault(tmp_path, home)
    env = runtime_env(home, bin_dir)
    entry = home / ".vault-git/bin/slopmeister-vault"
    init = subprocess.run([str(entry), "init"], env=env, capture_output=True, text=True)
    assert init.returncode == 0, init.stderr
    (vault / "note.md").write_text("only this named note\n")
    marker = _attack(tmp_path, attack, env)
    args = [str(entry), "commit", "Record note", "--", "note.md"]
    result = subprocess.run(args, env=env, stdout=terminal, stderr=subprocess.PIPE, text=True)
    assert not marker.exists(), result.stderr
    assert result.returncode == 0, result.stderr
    command = [str(entry.with_name("vaultgit")), "show", "--format=", "--name-only", "HEAD"]
    committed = subprocess.check_output(command, env=runtime_env(home, bin_dir), text=True)
    assert committed.strip() == "note.md"
    content = subprocess.check_output(
        [*command[:1], "show", "HEAD:note.md"], env=runtime_env(home, bin_dir), text=True
    )
    assert content == "only this named note\n"


def test_installed_named_commit_reaches_the_linked_default_vault(tmp_path):
    """Escaping bug: a runtime or wrapper default left on the old path fails every named commit."""
    home, bin_dir = machine(tmp_path)
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    vault = linked_vault(tmp_path, home)
    env = {
        **runtime_env(home, bin_dir),
        "PYTHONPATH": str(home / ".vault-git/lib"),
        "SLOPMEISTER_VAULT_LOCKED": "1",
    }
    runtime = [sys.executable, "-P", "-s", "-m", "slopmeister_vault"]
    init = subprocess.run([*runtime, "init"], env=env, capture_output=True, text=True)
    assert init.returncode == 0, init.stderr
    (vault / "_system/moved.md").write_text("# Moved\n")
    commit = subprocess.run(
        [*runtime, "commit", "Record the move", "--", "_system/moved.md"],
        env=env,
        capture_output=True,
        text=True,
    )
    assert commit.returncode == 0, commit.stderr
    log = subprocess.run(
        [str(home / ".vault-git/bin/vaultgit"), "log", "-1", "--name-only", "--format=%s"],
        env=env,
        capture_output=True,
        text=True,
    )
    assert log.stdout.split() == ["Record", "the", "move", "_system/moved.md"]


def scheduled_job(home, bin_dir, cwd, **overrides):
    env = {
        **runtime_env(home, bin_dir),
        "SLOPMEISTER_VAULT_LOCKED": "1",
        "VAULT_NOTIFY": "0",
        "SLOPMEISTER_PLATFORM": "linux",
        **overrides,
    }
    job = subprocess.run(
        [str(home / ".vault-git/bin/vault-commit.sh")],
        env=env,
        cwd=cwd,
        capture_output=True,
        text=True,
    )
    assert job.returncode == 0, job.stderr
    return (home / ".vault-git/vault-commit.log").read_text()


def scheduled_machine(root):
    root.mkdir(parents=True, exist_ok=True)
    home, bin_dir = machine(root)
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    command = ["git", "init", "--bare", "-q", str(home / ".vault-git/obsidian.git")]
    subprocess.run(command, env=runtime_env(home, bin_dir), check=True)
    return home, bin_dir


@pytest.mark.parametrize("override", [{}, {"SLOPMEISTER_VAULT": "home/.slopmeister/vault"}])
def test_scheduled_job_writes_the_bundle_beside_the_linked_vault(tmp_path, override):
    """Escaping bug: the bundle lands beside the link or, for a relative override, in /Backups."""
    home, bin_dir = scheduled_machine(tmp_path)
    vault = linked_vault(tmp_path, home)
    log = scheduled_job(home, bin_dir, tmp_path, **override)
    assert "committed" in log and "bundle written" in log, log
    assert (vault.parent / "Backups/vault-history.bundle").is_file()
    assert not (home / ".slopmeister/Backups").exists()


def test_other_mac_bundle_cannot_cover_missing_local_run(tmp_path):
    """A fresh backup on one Mac must never hide a failed job on the other Mac."""
    machines = []
    for alias in ("mac", "mac-two"):
        home, bin_dir = scheduled_machine(tmp_path / alias)
        host_file = home / ".config/slopmeister/host"
        host_file.parent.mkdir(parents=True, exist_ok=True)
        host_file.write_text(f"{alias}\n")
        machines.append((home, bin_dir))
    first, second = machines
    vault = linked_vault(tmp_path, first[0])
    (second[0] / ".slopmeister").mkdir(exist_ok=True)
    (second[0] / ".slopmeister/vault").symlink_to(vault)
    assert "bundle written" in scheduled_job(*first, tmp_path, SLOPMEISTER_PLATFORM="darwin")
    assert results(*first)["vault-history"]["status"] == "ok"
    backups = vault.parent / "Backups"
    (backups / "vault-history.bundle").touch()
    missing = results(*second)["vault-history"]
    assert missing["status"] == "problem" and "vault-history-mac-two.bundle" in missing["evidence"]
    bundle = backups / "vault-history-mac.bundle"
    before = bundle.read_bytes(), bundle.stat().st_mtime_ns
    sibling_temp = backups / ".vault-history-mac.bundle.tmp"
    sibling_temp.write_bytes(b"first Mac's next bundle in progress")
    assert "bundle written" in scheduled_job(*second, tmp_path, SLOPMEISTER_PLATFORM="darwin")
    assert results(*second)["vault-history"]["status"] == "ok"
    assert (bundle.read_bytes(), bundle.stat().st_mtime_ns) == before
    assert sibling_temp.read_bytes() == b"first Mac's next bundle in progress"


@pytest.mark.parametrize("label", [None, b"../elsewhere\n", b"mac\nmac-two\n", b"mac\0\n"])
def test_bad_mac_alias_keeps_local_snapshots_and_leaves_legacy_bundle(tmp_path, label):
    """The wrong alias must not overwrite an existing backup or stop local history."""
    home, bin_dir = scheduled_machine(tmp_path)
    vault = linked_vault(tmp_path, home)
    host_file = home / ".config/slopmeister/host"
    if label is not None:
        host_file.parent.mkdir(parents=True, exist_ok=True)
        host_file.write_bytes(label)
    legacy = vault.parent / "Backups/vault-history.bundle"
    legacy.parent.mkdir()
    legacy.write_bytes(b"legacy bundle kept for recovery")
    log = scheduled_job(home, bin_dir, tmp_path, SLOPMEISTER_PLATFORM="darwin")
    assert "committed" in log and "bundle skipped, missing or invalid machine alias" in log, log
    assert list(legacy.parent.iterdir()) == [legacy]
    assert legacy.read_bytes() == b"legacy bundle kept for recovery"
    history = results(home, bin_dir)["vault-history"]
    assert history["status"] == "problem"
    assert "missing or invalid machine alias" in history["evidence"]


def test_the_launcher_is_also_on_path_under_the_name_the_allow_rules_use(tmp_path):
    """Without it the instructed bare command does not resolve and every commit prompts."""
    home, bin_dir = machine(tmp_path)
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    on_path = home / ".local/bin/slopmeister-vault"
    assert on_path.read_bytes() == (ROOT / "plots/vault/bin/slopmeister-vault").read_bytes()
    assert os.access(on_path, os.X_OK)
