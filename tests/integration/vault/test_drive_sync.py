"""The Drive sync command against a recording stand-in for rclone. Nothing is synced."""

from pathlib import Path
import stat

import pytest

from tests.support.drive_sync import World
from tests.support.drive_sync import world as world
from tests.support.vault_lint import run as lint_vault

SAFETY = (
    "--max-delete\n2\n",
    "--conflict-resolve\nnewer\n",
    "--conflict-loser\nnum\n",
    "--conflict-suffix\nsync-conflict-linux,sync-conflict-drive\n",
    "--suffix-keep-extension\n",
    "--create-empty-src-dirs\n",
    "--drive-skip-gdocs\n",
    "--drive-skip-shortcuts\n",
    "--resilient\n",
    "--max-lock\n2m\n",
)


def test_vault_run_carries_every_safety_flag_and_private_state(world: World) -> None:
    """Bugs: a guard dropped from the command spreads a mass deletion or loses the older edit,
    and a state folder others can read exposes the names of private documents."""
    assert world.run("vault").returncode == 0
    recorded = world.recorded()
    assert recorded.startswith(f"bisync\n{world.vault}\ndrive:obsidian\n")
    assert f"--workdir\n{world.state}\n" in recorded
    assert [flag for flag in SAFETY if flag not in recorded] == []
    assert "--filter" not in recorded and "--resync" not in recorded and "--force" not in recorded
    assert "--recover" not in recorded and "--resync-mode" not in recorded
    assert stat.S_IMODE(world.state.stat().st_mode) == 0o700


def test_documents_run_leaves_the_vault_folder_to_the_vault_run(world: World) -> None:
    """Bug: the documents run syncs the vault a second time, outside its deletion guard."""
    assert world.run("documents").returncode == 0
    recorded = world.recorded()
    assert recorded.startswith(f"bisync\n{world.documents}\ndrive:\n")
    assert "--filter\n- /obsidian/**\n" in recorded
    assert [flag for flag in SAFETY if flag not in recorded] == []


@pytest.mark.parametrize(
    "args", [(), ("notes",), ("vault", "--recover"), ("vault", "--force", "--resync")]
)
def test_unknown_mode_or_argument_never_reaches_rclone(world: World, args: tuple[str, ...]) -> None:
    """Unknown CLI arguments must not change the fixed sync configuration."""
    result = world.run(*args)
    assert result.returncode == 2 and "usage" in result.stderr
    assert world.recorded() == ""


def test_rclone_failure_is_the_command_failure(world: World) -> None:
    """Bug: a refused or failed sync exits 0, so the timer and the doctor read it as healthy."""
    assert world.run("vault", FAKE_EXIT="7").returncode == 7
    assert world.run("vault", "--force", FAKE_EXIT="1").returncode == 1
    assert "--force\n" in world.recorded()


def test_resync_refuses_a_folder_that_holds_files(world: World) -> None:
    """Bug: a recovery resync lets an older local file overwrite the newer Drive version."""
    world.vault.mkdir()
    (world.vault / "note.md").write_text("unsynced\n")
    refused = world.run("vault", "--resync")
    assert refused.returncode == 2 and "empty" in refused.stderr
    assert world.recorded() == ""
    (world.vault / "note.md").unlink()
    assert world.run("vault", "--resync").returncode == 0
    assert "--resync\n--resync-mode\nnewer\n" in world.recorded()


@pytest.mark.parametrize(("version", "status"), [("1.74.1", 2), ("1.74.2", 0), ("1.100.0", 0)])
def test_rclone_before_the_conflict_fix_is_refused(world: World, version: str, status: int) -> None:
    """Bug: an older rclone accepts the flags and renames the newer version away too."""
    result = world.run("vault", FAKE_VERSION=version)
    assert result.returncode == status
    assert (world.recorded() == "") == bool(status)


@pytest.mark.parametrize(
    ("mode", "message", "status", "expected"),
    [
        ("vault", "Duplicate object found in destination - ignoring", 0, 1),
        ("vault", "Duplicate object found in source - ignoring", 0, 1),
        ("vault", "Duplicate directory found in destination - ignoring", 0, 1),
        ("vault", "Duplicate object found in destination - ignoring", 7, 7),
        ("documents", "Duplicate object found in destination - ignoring", 0, 0),
        ("vault", "ordinary sync message", 0, 0),
        ("vault", "ordinary sync message", 7, 7),
    ],
)
def test_duplicate_vault_entries_fail_without_hiding_output_or_rclone_errors(
    world: World, mode: str, message: str, status: int, expected: int
) -> None:
    stdout, stderr = "ordinary stdout\n", f"NOTICE: folder/note.md: {message}\nlast stderr\n"
    done = world.run(mode, FAKE_STDOUT=stdout, FAKE_STDERR=stderr, FAKE_EXIT=str(status))
    assert done.stdout == stdout and done.stderr == stderr
    assert done.returncode == expected
    assert world.recorded().startswith("bisync\n")
    assert not list(world.state.glob("output.*"))


@pytest.mark.parametrize("args", [(), ("--area", "fields/demo")])
@pytest.mark.parametrize("base", ["fields/demo/x.md", "other/x.md", None])
def test_numbered_drive_copy_needs_its_base_beside_it(
    tmp_path: Path, args: tuple[str, ...], base: str | None
) -> None:
    vault = tmp_path / "vault"
    copy = vault / "fields/demo/x (1).md"
    copy.parent.mkdir(parents=True)
    copy.write_text("# Copy with unique text\n")
    if base:
        path = vault / base
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("# Base\n")
    before = {p: p.read_bytes() for p in vault.rglob("*.md")}
    done = lint_vault(vault, *args)
    paired = base == "fields/demo/x.md"
    assert done.returncode == int(paired), done.stdout
    assert ("fields/demo/x (1).md" in done.stdout) == paired
    if paired:
        assert "compare with fields/demo/x.md" in done.stdout
        assert "candidate" in done.stdout and "keep both" in done.stdout
    assert "git merge-file" not in done.stdout and "remove" not in done.stdout
    assert {p: p.read_bytes() for p in vault.rglob("*.md")} == before


@pytest.mark.parametrize(
    ("name", "args", "reported"),
    [
        ("x (12).pdf", (), True),
        ("nested/x (2).md", ("--area", "fields/demo"), True),
        ("nested/x (2).md", ("--area", "fields/demo", "--shallow"), False),
        ("x (2).md", ("--area", "fields/demo", "--shallow"), True),
        (".hidden/x (1).md", (), False),
        ("x (0).md", (), False),
        ("x (draft).md", (), False),
    ],
)
def test_numbered_copy_selection_respects_visibility_and_scope(
    tmp_path: Path, name: str, args: tuple[str, ...], reported: bool
) -> None:
    vault = tmp_path / "vault"
    copy = vault / "fields/demo" / name
    copy.parent.mkdir(parents=True)
    copy.write_text("copy\n")
    copy.with_name("x" + copy.suffix).write_text("base\n")
    done = lint_vault(vault, *args)
    assert done.returncode == int(reported), done.stdout
    assert (str(copy.relative_to(vault)) in done.stdout) == reported


@pytest.mark.parametrize("args", [(), ("--area", "area")])
@pytest.mark.parametrize("base_exists", [False, True])
def test_numbered_conflict_name_never_gets_conflict_merge_guidance(
    tmp_path: Path, args: tuple[str, ...], base_exists: bool
) -> None:
    vault = tmp_path / "vault"
    area = vault / "area"
    area.mkdir(parents=True)
    copy = "area/x.sync-conflict-drive1 (1).md"
    (vault / copy).write_text("numbered copy\n")
    if base_exists:
        (area / "x.sync-conflict-drive1.md").write_text("conflict copy\n")
    done = lint_vault(vault, *args)
    assert f"  {copy}\n" not in done.stdout
    assert f"{copy}: conflict copy" not in done.stdout
    assert (f"{copy}: numbered copy candidate" in done.stdout) == base_exists
    assert done.returncode == int(base_exists)


@pytest.mark.parametrize("args", [(), ("--area", "area")])
def test_extensionless_numbered_note_keeps_its_real_conflict_report(
    tmp_path: Path, args: tuple[str, ...]
) -> None:
    vault = tmp_path / "vault"
    (vault / "area").mkdir(parents=True)
    copy = "area/Plan (2).sync-conflict-linux1"
    (vault / copy).write_text("older note\n")
    done = lint_vault(vault, *args)
    assert done.returncode == 1 and copy in done.stdout
    assert "numbered copy candidate" not in done.stdout
