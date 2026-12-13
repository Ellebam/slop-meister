"""A bot Orca made gets its job, in whichever order the bot and the home install came."""

import os
from pathlib import Path
import shutil
import subprocess
import sys

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.workstation import install, state
from tests.support.workstation import ROOT, healthy, machine, results, workstation

STARTER = "# {0}\n\nDescribe {0} here: what it is for, how it talks, and what it must never do.\n"
MAIN, CUSTOM = "dispatcher", "shopbot"
OWN = "# Gardener\n\nI water the plants.\n"


def _orca_creates(home: Path, name: str, soul: str | None = None) -> Path:
    """Orca's own rule: a folder already on disk is never reused, the next free suffix is."""
    bots, suffix = home / ".orca/bots", 1
    folder = bots / name
    while folder.exists():
        suffix += 1
        folder = bots / f"{name}-{suffix}"
    folder.mkdir(parents=True)
    (folder / "bot.json").write_text("{}\n")
    (folder / "SOUL.md").write_text(STARTER.format(name) if soul is None else soul)
    return folder


def _checkout(tmp_path: Path) -> Path:
    """A checkout of its own, because the list of bots is read from its job files."""
    root = tmp_path / "checkout"
    for part in ("bin", "slopmeister", "src", "plots", "dist"):
        shutil.copytree(ROOT / part, root / part, ignore=shutil.ignore_patterns("__pycache__"))
    job = '+++\nplots = ["example-app"]\n+++\n\n# Shopbot\n\nYou run the shop.\n'
    (root / f"plots/home/orca/bots/{CUSTOM}.md").write_text(job)
    _render(root)
    return root


def _render(root: Path, *, commit: bool = False) -> None:
    run = subprocess.run(
        [sys.executable, "bin/slopmeister", "render"],
        cwd=root,
        capture_output=True,
        text=True,
        check=False,
    )
    assert run.returncode == 0, run.stderr
    if commit:
        _git(root, "init", "--quiet")
        _git(root, "add", "--all", "dist/orca")
        _git(root, "commit", "--quiet", "--message", "render")


def _git(root: Path, *args: str) -> None:
    identity = ("-c", "user.name=Test", "-c", "user.email=test@example.invalid")
    command = ["git", *identity, "-c", "commit.gpgsign=false", *args]
    subprocess.run(command, cwd=root, capture_output=True, check=True)


def _append(path: Path, text: str) -> None:
    path.write_text(path.read_text() + text)


def _rewrite(job: Path) -> None:
    job.write_text(job.read_text().replace("You run the shop.", "You run the garden."))


@pytest.mark.parametrize("order", ["create-first", "install-first"])
def test_both_orders_give_each_bot_its_job(tmp_path, order):
    """Bug: an install before the bot exists takes its folder, so Orca starts it in an empty one."""
    home, bin_dir = machine(tmp_path, bots=())
    root = _checkout(tmp_path)

    def run(*args):
        found = workstation(home, bin_dir, *args, checkout=root)
        assert found.returncode == 0, found.stderr
        return found.stdout

    if order == "install-first":
        assert f"no Orca bot yet, create it in Orca first, skipping: .orca/bots/{MAIN}" in run(
            "install", "--all"
        )
        assert not (home / ".orca/bots").exists()
    folders = [_orca_creates(home, name) for name in (MAIN, CUSTOM)]
    assert [folder.name for folder in folders] == [MAIN, CUSTOM]
    files = ("SOUL.md", ".claude/settings.json", ".claude/service-actions")
    named = [f".orca/bots/{name}/{file}" for name in (MAIN, CUSTOM) for file in files]
    run("install", *named)
    for folder in folders:
        soul = (folder / "SOUL.md").read_bytes()
        assert soul == (root / f"dist/orca/bots/{folder.name}/SOUL.md").read_bytes()
        (backup,) = home.glob(f".slopmeister-backup/*/.orca/bots/{folder.name}/SOUL.md")
        assert backup.read_text() == STARTER.format(folder.name)
    assert "You run the shop." in (folders[1] / "SOUL.md").read_text()
    # The last entry also trusts the folder, without it Claude skips the bot's deny list.
    diff = run("diff")
    assert all(f"unchanged: {name}" in diff for name in named)


@pytest.mark.parametrize("earlier_install", [False, True])
def test_a_bot_orca_has_not_made_is_not_drift(tmp_path, earlier_install):
    """Bug: a machine without bots, or with folders of an earlier install, always reads drifted."""
    home, bin_dir = healthy(tmp_path)
    shutil.rmtree(home / f".orca/bots/{MAIN}")
    if earlier_install:
        (home / f".orca/bots/{MAIN}").mkdir()
        (home / f".orca/bots/{MAIN}/SOUL.md").write_text(OWN)
        (home / f".orca/bots/{MAIN}/SOUL.md").chmod(0)
    before = sorted(home.glob(f".orca/bots/{MAIN}/**/*"))
    assert results(home, bin_dir)["home-install"]["status"] == "ok"
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    assert sorted(home.glob(f".orca/bots/{MAIN}/**/*")) == before
    assert f"~/.orca/bots/{MAIN}" not in workstation(home, bin_dir, "drift").stdout


@pytest.mark.parametrize("text", [STARTER.format("Shop Bot"), "\n"])
def test_the_doctor_names_a_bot_without_a_job(tmp_path, text):
    """Bug: a bot that knows only its name reads healthy."""
    home, bin_dir = healthy(tmp_path)
    _orca_creates(home, CUSTOM, text)
    found = results(home, bin_dir)["bots"]
    assert found["status"] == "problem" and CUSTOM in found["evidence"]
    assert found["fix"].endswith("src/skills/workstation/plots-and-bots.md#bots")


@pytest.mark.parametrize("text", [OWN, STARTER.format("Gardener") + "\nI water the plants.\n"])
def test_the_doctor_is_quiet_on_a_bot_with_its_own_text(tmp_path, text):
    """Bug: the operator's own bot, which Slopmeister knows nothing about, is reported."""
    home, bin_dir = healthy(tmp_path)
    _orca_creates(home, "gardener", text)
    (home / ".orca/bots/group-garden").mkdir()
    found = results(home, bin_dir)
    assert {found[name]["status"] for name in ("bots", "home-install")} == {"ok"}


def test_an_install_keeps_operator_text_until_it_is_saved(tmp_path):
    """Bug: an install replaces what the operator wrote in a bot and leaves only a backup."""
    home, bin_dir = machine(tmp_path, bots=())
    root = _checkout(tmp_path)
    _render(root, commit=True)
    changed, unchanged = (_orca_creates(home, name) / "SOUL.md" for name in (MAIN, CUSTOM))
    names = [f".orca/bots/{name}/SOUL.md" for name in (MAIN, CUSTOM)]
    note, jobs = "Ask before you order seeds.", root / "plots/home/orca/bots"

    def run(*args):
        return workstation(home, bin_dir, *args, checkout=root)

    assert run("install", names[1]).returncode == 0
    _append(changed, f"\n{note}\n")
    _rewrite(jobs / f"{CUSTOM}.md")
    _render(root, commit=True)

    before = changed.read_bytes()
    found = run("install", *names)
    assert found.returncode == 1 and f"bot text not saved yet: {MAIN}" in found.stderr
    # The starter above the note is Orca's, so only the note stops the install.
    assert f"kept: {names[0]}" in found.stdout
    assert note not in found.stdout and f"plots/home/orca/bots/{MAIN}.md" in found.stdout
    assert changed.read_bytes() == before and "no job file" not in run("diff").stdout
    # Only Git still holds the line of the older render that this update removes.
    assert "You run the garden." in unchanged.read_text()
    assert f"--- {names[0]} ---\n  holds text its job file lacks" in run("diff").stdout

    _append(jobs / f"{MAIN}.md", f"\n{note}\n")
    _render(root)
    assert run("install", *names).returncode == 0
    assert note in changed.read_text() and STARTER.format(MAIN) not in changed.read_text()


@pytest.mark.parametrize("git", ["never committed", "unreadable"])
def test_a_render_that_git_does_not_hold_is_never_replaced(tmp_path, git):
    """Bug: a job file that was installed and never committed is taken for an older render."""
    home, bin_dir = machine(tmp_path, bots=())
    root = _checkout(tmp_path)
    if git == "unreadable":
        assert workstation(home, bin_dir, "install", ".slopmeister/checkout").returncode == 0
        (root / ".git").write_text("gitdir: /nowhere\n")
    else:
        _git(root, "init", "--quiet")
    soul = _orca_creates(home, CUSTOM) / "SOUL.md"
    name = f".orca/bots/{CUSTOM}/SOUL.md"
    assert workstation(home, bin_dir, "install", name, checkout=root).returncode == 0
    before = soul.read_bytes()
    _rewrite(root / f"plots/home/orca/bots/{CUSTOM}.md")
    _render(root)
    found = workstation(home, bin_dir, "install", name, checkout=root)
    assert found.returncode == 1 and "bot text not saved yet" in found.stderr
    assert soul.read_bytes() == before


@pytest.mark.parametrize(
    ("text", "named"),
    [
        (OWN, True),
        (STARTER.format("Gardener") + "\nI water the plants.\n", True),
        (STARTER.format("Gardener").replace("# Gardener", "# Gardener, ask first"), True),
        (STARTER.format("Gardener"), False),
        ("\n", False),
    ],
)
def test_the_diff_names_a_bot_with_its_own_text_and_no_job_file(tmp_path, text, named):
    """Bug: the weekly session never hears of a bot that only the operator's Orca knows."""
    home, bin_dir = machine(tmp_path)
    _orca_creates(home, "gardener", text)
    found = workstation(home, bin_dir, "diff")
    assert found.returncode == 0
    assert ("no job file: .orca/bots/gardener/SOUL.md" in found.stdout) is named


def test_an_unchanged_render_from_a_merge_updates(tmp_path):
    """Bug: a plain Git log shows no line of a merge resolution, so its render looks edited."""
    home, bin_dir = machine(tmp_path, bots=())
    root = _checkout(tmp_path)
    _render(root, commit=True)
    _git(root, "checkout", "--quiet", "-b", "side")
    _git(root, "commit", "--quiet", "--allow-empty", "--message", "side")
    _git(root, "checkout", "--quiet", "-")
    _git(root, "merge", "--quiet", "--no-ff", "--no-commit", "side")
    job = root / f"plots/home/orca/bots/{CUSTOM}.md"
    first = job.read_text()
    _rewrite(job)
    _render(root, commit=True)
    soul, name = _orca_creates(home, CUSTOM) / "SOUL.md", f".orca/bots/{CUSTOM}/SOUL.md"
    assert workstation(home, bin_dir, "install", name, checkout=root).returncode == 0
    assert "You run the garden." in soul.read_text()
    job.write_text(first)
    _render(root, commit=True)
    found = workstation(home, bin_dir, "install", name, checkout=root)
    assert found.returncode == 0 and "You run the shop." in soul.read_text(), found.stdout


@pytest.mark.parametrize("moment", ["after the scan", "while the new file is staged"])
def test_text_saved_during_an_install_is_kept(tmp_path, monkeypatch, moment):
    """Bug: the operator saves a line after a comparison, and the write that follows drops it."""
    home, _ = machine(tmp_path, bots=())
    soul = _orca_creates(home, MAIN) / "SOUL.md"
    owner, name = (state, "items") if moment == "after the scan" else (os, "fsync")
    real = getattr(owner, name)

    def late(argument, **kwargs):
        found = real(argument, **kwargs)
        if owner is state or list(soul.parent.glob(".*")):
            soul.write_text(OWN)
        return found

    monkeypatch.setattr(owner, name, late)
    with pytest.raises(SlopmeisterError, match=f"not saved yet: {MAIN}"):
        install.install(home, {f".orca/bots/{MAIN}/SOUL.md"})
    assert soul.read_text() == OWN and not list(soul.parent.glob(".*"))
