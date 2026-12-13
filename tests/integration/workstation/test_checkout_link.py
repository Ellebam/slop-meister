"""Everything an install delivers reaches the checkout through one link, in any folder."""

from pathlib import Path
import re
import shutil
import subprocess

import pytest

from slopmeister.quality import style
from slopmeister.workstation import checkout
from tests.support.repos import git
from tests.support.workstation import ROOT, machine, results, workstation

THROUGH_LINK = re.compile(r"(?:~|\$HOME|\$\{HOME\}|%h)/\.slopmeister/checkout((?:/[\w.-]+)*)")
HOOK = ".claude/bot-housekeeping-hook.sh"


def _clone(folder: Path) -> Path:
    for part in ("bin", "slopmeister", "src", "plots", "dist"):
        shutil.copytree(ROOT / part, folder / part, ignore=shutil.ignore_patterns("__pycache__"))
    git(folder, "init", "-q", "-b", "main")
    git(folder, "add", "bin")
    git(folder, "commit", "-q", "-m", "Initial")
    return folder


def _install(home: Path, bin_dir: Path, source: Path, *names: str, platform: str = "darwin"):
    return workstation(
        home, bin_dir, "install", *names, checkout=source, SLOPMEISTER_PLATFORM=platform
    )


@pytest.mark.parametrize("platform", ["darwin", "linux"])
def test_every_installed_path_reaches_a_checkout_in_another_folder(tmp_path, platform):
    """Bug: hooks, services, skills and bot text name one folder and miss a checkout elsewhere."""
    home, bin_dir = machine(tmp_path)
    source = _clone(home / "development/slop-meister")
    run = _install(home, bin_dir, source, "--all", platform=platform)
    assert run.returncode == 0, run.stderr
    link = home / checkout.NAME
    assert link.readlink() == source
    reached = set()
    for path in sorted(home.rglob("*")):
        if path.is_symlink() or not path.is_file() or path.is_relative_to(source):
            continue
        text = path.read_text(errors="replace").replace(str(home), "~")
        assert not style.FIXED_CHECKOUT.search(text), path
        for found in THROUGH_LINK.findall(text):
            assert (link / found.strip("/").rstrip(".")).exists(), f"{path} names {found}"
            reached.add(path.relative_to(home).parts[0])
    service = "Library" if platform == "darwin" else ".config"
    assert {".claude", ".orca", service} <= reached


def test_the_installed_hook_runs_the_checkouts_own_script(tmp_path):
    """Bug: the hook exits quietly because its script is not below the folder it names."""
    home, bin_dir = machine(tmp_path)
    source = _clone(home / "development/slop-meister")
    run = _install(home, bin_dir, source, HOOK)
    assert run.returncode == 0, run.stderr
    # A named install also sets the link when nothing is there, or the hook would reach nothing.
    assert f"installed: {checkout.NAME}" in run.stdout
    script = source / "dist/claude/skills/plot-session/scripts/context_redispatch.py"
    script.write_text('print(\'{"action": "protected", "compactions": 21}\')\n')
    env = {
        "PATH": f"{bin_dir}:/usr/bin:/bin",
        "HOME": str(home),
        "CLAUDE_PROJECT_DIR": str(home / ".orca/bots/sample"),
    }
    hook = subprocess.run(
        ["/bin/sh", str(home / HOOK), "compact"], env=env, capture_output=True, text=True
    )
    assert "--questions-clear" in hook.stdout


def test_an_install_from_a_task_worktree_links_the_main_checkout(tmp_path):
    """Bug: the link leads to a worktree, and every bot loses its skills when that goes away."""
    home, bin_dir = machine(tmp_path)
    source = _clone(home / "development/slop-meister")
    for part in ("slopmeister", "src", "plots", "dist"):
        git(source, "add", part)
    git(source, "commit", "-q", "-m", "All")
    worktree = source / ".worktrees/task"
    git(source, "worktree", "add", "-q", "-b", "task", str(worktree))
    run = _install(home, bin_dir, worktree, checkout.NAME)
    assert run.returncode == 0, run.stderr
    assert (home / checkout.NAME).readlink() == source
    # Neither a main checkout that cannot run nor a worktree Git no longer knows is linked.
    (source / checkout.COMMAND).chmod(0o644)
    for _ in ("already linked", "link missing"):
        refused = _install(home, bin_dir, worktree, checkout.NAME)
        assert refused.returncode == 1 and f"{source} is not a main checkout" in refused.stderr
        (home / checkout.NAME).unlink(missing_ok=True)
    (worktree / ".git").write_text("gitdir: /nowhere\n")
    refused = _install(home, bin_dir, worktree, checkout.NAME)
    assert refused.returncode == 1 and f"{worktree} is not a main checkout" in refused.stderr
    assert not (home / checkout.NAME).is_symlink()


def test_a_moved_checkout_is_reported_and_the_next_install_repairs_the_link(tmp_path):
    """Bug: after a move the link stays broken and the doctor still reads ok."""
    home, bin_dir = machine(tmp_path)
    source = _clone(home / "projects/tools")
    assert _install(home, bin_dir, source, checkout.NAME).returncode == 0
    assert results(home, bin_dir)["checkout"]["status"] == "ok"
    moved = source.rename(home / "slop")
    source.mkdir()  # The old folder can stay behind without the checkout.
    row = results(home, bin_dir)["checkout"]
    assert row["status"] == "problem" and str(source) in row["evidence"]
    assert row["fix"].endswith(f"task home:install -- {checkout.NAME}")
    beside = home / ".slopmeister/.checkout.new"
    beside.write_text("mine\n")
    run = _install(home, bin_dir, moved, HOOK)
    assert run.returncode == 0 and f"{checkout.NAME} led to {source}" in run.stdout
    assert beside.read_text() == "mine\n"
    assert sorted(path.name for path in beside.parent.iterdir()) == [beside.name, "checkout"]
    assert (home / checkout.NAME).readlink() == moved
    (home / checkout.NAME).unlink()
    assert "is missing" in results(home, bin_dir)["checkout"]["evidence"]


@pytest.mark.parametrize("kind", ["file", "folder"])
def test_a_real_file_or_folder_at_the_link_is_kept(tmp_path, kind):
    """Bug: the install removes the operator's own data to make room for the link."""
    home, bin_dir = machine(tmp_path)
    kept = home / checkout.NAME
    kept.parent.mkdir(parents=True)
    if kind == "folder":
        kept.mkdir()
        kept = kept / "notes.md"
    kept.write_text("mine\n")
    for names in (["--all"], [HOOK]):
        run = workstation(home, bin_dir, "install", *names)
        assert run.returncode != 0 and f"{checkout.REFUSED}: {checkout.NAME}" in run.stderr
    assert kept.read_text() == "mine\n" and not (home / checkout.NAME).is_symlink()
