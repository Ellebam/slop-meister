"""The scheduled job against a scratch vault and repository. Nothing live is touched."""

import fcntl
import os
from pathlib import Path
import shlex
import subprocess
import sys
import time

import pytest

from tests.integration.vault import subprocess_env
from tests.support.fakes import fake_binary
from tests.support.repos import GIT_ENV

ROOT = Path(__file__).resolve().parents[3]
JOB = ROOT / "plots/vault/bin/vault-commit.sh"
LOCK = ROOT / "plots/vault/bin/vault-lock.py"
TWO_DAYS = 2 * 24 * 60 * 60


class World:
    def __init__(self, root: Path) -> None:
        self.vault = root / "drive/vault"
        self.git_dir = root / "vault.git"
        self.log = root / "vault-commit.log"
        self.bundle = root / "drive/Backups/vault-history.bundle"
        (self.vault / "_system").mkdir(parents=True)
        self.note = self.vault / "_system/start.md"
        self.note.write_text("# Start\n")
        lock = fake_binary(
            root / "bin",
            "vault-lock.py",
            f'exec {shlex.quote(sys.executable)} {shlex.quote(str(LOCK))} "$@"',
        )
        self.env = subprocess_env() | {
            **GIT_ENV,
            "HOME": str(root / "home"),
            "SLOPMEISTER_PLATFORM": "linux",
            "SLOPMEISTER_VAULT": str(self.vault),
            "VAULT_GIT_DIR": str(self.git_dir),
            "VAULT_LOG": str(self.log),
            "VAULT_LOCK": str(lock),
            "VAULT_NOTIFY": "0",
        }
        self.fresh_repository()

    def fresh_repository(self) -> None:
        subprocess.run(["rm", "-rf", str(self.git_dir)], check=True)
        subprocess.run(["git", "init", "--bare", "-q", "-b", "main", str(self.git_dir)], check=True)

    def git(self, *args: str) -> str:
        command = ["git", f"--git-dir={self.git_dir}", f"--work-tree={self.vault}", *args]
        return subprocess.run(
            command, env=self.env, capture_output=True, text=True, check=True
        ).stdout.strip()

    def run(self, locked: bool = True) -> str:
        """One job run, the log it left. `locked` skips the lease like the helper's re-entry."""
        env = {**self.env, **({"SLOPMEISTER_VAULT_LOCKED": "1"} if locked else {})}
        job = subprocess.run([str(JOB)], env=env, capture_output=True, text=True, check=False)
        assert job.returncode == 0, job.stderr
        return self.log.read_text() if self.log.exists() else ""

    def aged_bundle(self) -> tuple[bytes, str]:
        """A bundle of the current history, old enough for the next run to rewrite it."""
        self.bundle.parent.mkdir(parents=True, exist_ok=True)
        self.git("bundle", "create", str(self.bundle), "--all")
        self.age_bundle()
        return self.bundle.read_bytes(), self.git("rev-parse", "HEAD")

    def age_bundle(self) -> None:
        old = time.time() - TWO_DAYS
        os.utime(self.bundle, (old, old))


@pytest.fixture
def world(tmp_path: Path) -> World:
    return World(tmp_path)


def _notifications(world: World, platform: str) -> Path:
    """Intercept both commands despite the job's fixed PATH. No host notification is sent."""
    capture = world.log.with_name("notifications")
    capture.touch()
    world.env.update(
        {
            "VAULT_NOTIFY": "1",
            "VAULT_TEST_CAPTURE": str(capture),
            "BASH_FUNC_uname%%": f"() {{ printf '%s\\n' {shlex.quote(platform)}; }}",
        }
    )
    for command in ("notify-send", "osascript"):
        world.env[f"BASH_FUNC_{command}%%"] = (
            f'() {{ printf \'%s\\0\' {command} "$@" >> "$VAULT_TEST_CAPTURE"; }}'
        )
    return capture


def _assert_notification(capture: Path, platform: str, message: str) -> None:
    expected = (
        ["notify-send", "--urgency=critical", "Vault commit", message]
        if platform == "Linux"
        else ["osascript", "-e", f'display notification "{message}" with title "Vault commit"']
    )
    assert capture.read_bytes().split(b"\0") == [value.encode() for value in expected] + [b""]


@pytest.mark.parametrize(("platform", "deleted", "total"), [("Linux", 26, 600), ("Darwin", 6, 100)])
def test_skipped_snapshot_notifies_and_preserves_history(
    world: World, platform: str, deleted: int, total: int
) -> None:
    """An unexpected deletion must refuse the snapshot and notify in that same run."""
    paths = [world.vault / f"note-{number}.md" for number in range(total)]
    for path in paths:
        path.write_text("# Note\n")
    world.run()
    head = world.git("rev-parse", "HEAD")
    bundle = world.bundle.read_bytes()
    for path in paths[:deleted]:
        path.unlink()
    capture = _notifications(world, platform)
    log = world.run()
    assert f"SKIPPED, {deleted} deletions" in log
    assert world.git("rev-parse", "HEAD") == head
    assert world.bundle.read_bytes() == bundle
    assert world.git("diff", "--cached", "--name-only") == ""
    _assert_notification(
        capture,
        platform,
        f"Skipped, {deleted} deletions staged. Inspect the vault before committing.",
    )
    for path in paths[1:deleted]:
        path.write_text("# Note\n")
    capture.write_bytes(b"")
    world.age_bundle()
    log = world.run()
    new_head = world.git("rev-parse", "HEAD")
    assert new_head != head and "committed" in log
    assert new_head in world.git("bundle", "list-heads", str(world.bundle))
    assert capture.read_bytes() == b""


def test_skipped_snapshot_still_writes_the_due_bundle(world: World) -> None:
    """Escaping bug: every skipped run also skipped the bundle, the only history off the machine."""
    paths = [world.vault / f"note-{number}.md" for number in range(30)]
    for path in paths:
        path.write_text("# Note\n")
    world.run()
    head = world.git("rev-parse", "HEAD")
    world.age_bundle()
    aged = world.bundle.stat().st_mtime
    world.log.write_text("")
    for path in paths[:26]:
        path.unlink()
    log = world.run()
    assert "SKIPPED, 26 deletions" in log and "bundle written" in log
    assert world.bundle.stat().st_mtime > aged
    assert world.git("bundle", "list-heads", str(world.bundle)).split()[0] == head
    assert world.git("diff", "--cached", "--name-only") == ""


def test_drive_icon_files_are_not_staged(world: World) -> None:
    """Escaping bug: Drive's Icon files, named with a final carriage return, entered history."""
    exclude = ROOT / "slopmeister/vault/runtime/exclude"
    (world.git_dir / "info/exclude").write_bytes(exclude.read_bytes())
    (world.vault / "Icon\r").write_text("")
    (world.vault / "_system/Icon\r").write_text("")
    world.run()
    assert world.git("ls-files") == "_system/start.md"


@pytest.mark.parametrize("platform", ["Linux", "Darwin"])
def test_rebuilt_repository_keeps_the_longer_bundle(world: World, platform: str) -> None:
    """Escaping bug: a fresh one-commit repository overwrites the only copy of the long history."""
    world.run()
    world.note.write_text("# Start\n\nSecond.\n")
    world.run()
    before, old_head = world.aged_bundle()
    world.fresh_repository()
    capture = _notifications(world, platform)
    log = world.run()
    assert world.bundle.read_bytes() == before
    assert "bundle kept" in log and "docs/vault-history-scheduled.md" in log
    assert old_head in world.git("bundle", "list-heads", str(world.bundle))
    assert world.git("rev-list", "--count", "HEAD") == "1"
    _assert_notification(
        capture,
        platform,
        "Bundle kept, the repository does not hold its history. See vault-commit.log.",
    )


@pytest.mark.parametrize("damaged", [b"not a bundle\n", b"# v2 git bundle\n"])
def test_unreadable_bundle_is_kept(world: World, damaged: bytes) -> None:
    """Escaping bug: a bundle Git cannot read right now is replaced, and its history with it."""
    world.run()
    world.bundle.write_bytes(damaged)
    world.age_bundle()
    log = world.run()
    assert world.bundle.read_bytes() == damaged and "bundle kept" in log


def test_repository_holding_the_bundle_heads_replaces_it(world: World) -> None:
    """Escaping bug: the guard refuses the normal daily bundle and the backup stops ageing."""
    world.run()
    _, old_head = world.aged_bundle()
    world.note.write_text("# Start\n\nSecond.\n")
    log = world.run()
    new_head = world.git("rev-parse", "HEAD")
    assert new_head != old_head and "bundle kept" not in log
    assert new_head in world.git("bundle", "list-heads", str(world.bundle))


def _refusing_hook(world: World) -> None:
    hook = world.git_dir / "hooks/pre-commit"
    hook.parent.mkdir(exist_ok=True)
    hook.write_text("#!/bin/sh\necho 'refused by the test hook' >&2\nexit 1\n")
    hook.chmod(0o755)


def _locked_index(world: World) -> None:
    (world.git_dir / "index.lock").write_text("")


@pytest.mark.parametrize(
    ("breakage", "line", "cause"),
    [
        (_refusing_hook, "commit failed", "refused by the test hook"),
        (_locked_index, "add failed", "index.lock"),
    ],
)
@pytest.mark.parametrize("platform", ["Linux", "Darwin"])
def test_failed_git_step_logs_its_cause_and_writes_no_bundle(
    world: World, breakage, line: str, cause: str, platform: str
) -> None:
    """Escaping bug: a failure is logged with no cause, a failed add as nothing to commit."""
    capture = _notifications(world, platform)
    breakage(world)
    log = world.run()
    assert line in log and cause in log
    assert "nothing to commit" not in log and not world.bundle.exists()
    _assert_notification(capture, platform, f"{line.capitalize()}, see vault-commit.log")


@pytest.mark.parametrize("platform", ["Linux", "Darwin"])
def test_bundle_failure_notifies_and_keeps_the_previous_bundle(world: World, platform: str) -> None:
    """A failed daily replacement must report its failure without losing the old backup."""
    world.run()
    before, _ = world.aged_bundle()
    (world.bundle.parent / ".vault-history.bundle.tmp").mkdir()
    capture = _notifications(world, platform)
    log = world.run()
    assert "bundle failed" in log and ".vault-history.bundle.tmp" in log
    assert world.bundle.read_bytes() == before
    _assert_notification(capture, platform, "Bundle failed, see vault-commit.log")


@pytest.mark.parametrize("platform", ["Linux", "Darwin"])
def test_notification_suppression_still_logs_the_failure(world: World, platform: str) -> None:
    """Scratch callers can disable delivery without hiding the failed snapshot."""
    capture = _notifications(world, platform)
    world.env["VAULT_NOTIFY"] = "0"
    _locked_index(world)
    assert "add failed" in world.run()
    assert capture.read_bytes() == b""


def test_busy_lock_leaves_a_line_in_the_log(world: World) -> None:
    """Escaping bug: a run that never started because of the lease leaves no trace."""
    # Portable runners may keep Python outside the scheduled job's fixed PATH.
    helper = world.git_dir.parent / "vault-lock.py"
    helper.write_text(f"#!{sys.executable}\n" + LOCK.read_text().split("\n", 1)[1])
    helper.chmod(0o700)
    world.env["VAULT_LOCK"] = str(helper)
    lock = world.git_dir / "slopmeister-coordination/commit.lock"
    lock.parent.mkdir(mode=0o700)
    with lock.open("w") as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        log = world.run(locked=False)
    assert "vault transaction busy" in log and "committed" not in log
