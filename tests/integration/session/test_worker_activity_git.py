"""A worker's activity read against real Git: companion repositories and removed files."""

import os
import shutil
import time

import pytest

from slopmeister.session import worker_status_activity as activity
from tests.support.repos import git, scratch_repo


def _later() -> tuple[int, int]:
    """A scan time after the fixture's commits, and an edit time between them and the scan."""
    now = time.time_ns() // 1_000_000 + 3_600_000
    return now, now - 1_000


def _touch(path, edited: int) -> None:
    os.utime(path, ns=(edited * 1_000_000, edited * 1_000_000))


def test_an_edit_in_a_companion_repository_is_work(tmp_path):
    """Bug: the read covered only the workspace's own repository, so a worker that edited only
    its companion repository looked idle and got a nudge."""
    workspace = scratch_repo(tmp_path / "task").resolve()
    (workspace / ".git/info/exclude").write_text("/.slopmeister-repos/\n")
    companion = scratch_repo(workspace / ".slopmeister-repos/library")
    now, edited = _later()
    _touch(companion / "README.md", edited)
    assert activity.activity(workspace, now)["workAt"] == edited
    # A companion folder that leads elsewhere leaves the work unknown, and so does a companion
    # root that leads elsewhere.
    companion.rename(tmp_path / "elsewhere")
    companion.symlink_to(tmp_path / "elsewhere")
    assert activity.activity(workspace, now) is None
    companion.unlink()
    (tmp_path / "elsewhere").rename(companion)
    _unsearchable(companion, workspace)
    root = workspace / ".slopmeister-repos"
    root.rename(tmp_path / "root")
    root.symlink_to(tmp_path / "root")
    assert activity.activity(workspace, now) is None


def test_replacing_a_tracked_link_is_work(tmp_path):
    """Bug: the read dated only regular files, so a worker that only replaced a tracked symbolic
    link after its nudge still looked stalled and was escalated."""
    workspace = scratch_repo(tmp_path / "task").resolve()
    link = workspace / "current"
    link.symlink_to("README.md")
    git(workspace, "add", "current")
    git(workspace, "commit", "-q", "-m", "Add the link")
    now, edited = _later()
    link.unlink()
    link.symlink_to("elsewhere")
    os.utime(link, ns=(edited * 1_000_000, edited * 1_000_000), follow_symlinks=False)
    assert activity.activity(workspace, now)["workAt"] == edited


@pytest.mark.parametrize("removal", ["deleted", "staged", "index only"])
def test_removing_a_tracked_file_changes_the_removed_set(tmp_path, removal):
    """Bug: a removed file has no time of its own, so a worker that only removed a tracked file
    after its nudge still looked stalled. Dating it by its folder then let a later save beside it
    count the same removal again. A removal from the index alone left the file's old time."""
    workspace = scratch_repo(tmp_path / "task").resolve()
    (workspace / "src").mkdir()
    for name in ("kept.py", "gone.py"):
        (workspace / "src" / name).write_text("value = 1\n")
    git(workspace, "add", "src")
    git(workspace, "commit", "-q", "-m", "Add sources")
    now, edited = _later()
    before = activity.activity(workspace, now)
    if removal == "deleted":
        (workspace / "src/gone.py").unlink()
    elif removal == "staged":
        git(workspace, "rm", "-q", "src/gone.py")
    else:
        git(workspace, "rm", "-q", "--cached", "src/gone.py")
    after = activity.activity(workspace, now)
    assert after["removed"] != before["removed"]
    _touch(workspace / "src", edited)
    assert activity.activity(workspace, now) == after


def test_a_mode_change_changes_the_removed_set(tmp_path):
    """Bug: chmod leaves the file's time, so a worker that only made a tracked script executable
    after its nudge, on disk or in the index alone, still looked stalled."""
    workspace = scratch_repo(tmp_path / "task").resolve()
    script = workspace / "build.sh"
    script.write_text("true\n")
    git(workspace, "add", "build.sh")
    git(workspace, "commit", "-q", "-m", "Add the script")
    now, _ = _later()
    before = activity.activity(workspace, now)
    # A mode staged in the index alone leaves the file on disk as it was.
    git(workspace, "update-index", "--chmod=+x", "build.sh")
    staged = activity.activity(workspace, now)
    assert staged["removed"] != before["removed"] and staged["workAt"] == before["workAt"]
    script.chmod(0o755)
    after = activity.activity(workspace, now)
    assert after["removed"] != staged["removed"]
    # Removing the executable script is a change too, not the same entry under another name.
    script.unlink()
    assert activity.activity(workspace, now)["removed"] != after["removed"]


def test_a_tracked_folder_replaced_by_a_link_leaves_its_target_unread(tmp_path):
    """Bug: the read checked a tracked file below a linked folder through the link, so a removal
    outside the worktree changed the removed set and reopened an escalated stall."""
    workspace = scratch_repo(tmp_path / "task").resolve()
    (workspace / "src").mkdir()
    (workspace / "src/kept.py").write_text("value = 1\n")
    git(workspace, "add", "src")
    git(workspace, "commit", "-q", "-m", "Add sources")
    now, _ = _later()
    before = activity.activity(workspace, now)
    outside = tmp_path / "outside"
    (workspace / "src").rename(outside)
    (workspace / "src").symlink_to(outside)
    linked = activity.activity(workspace, now)
    assert linked["removed"] != before["removed"]
    (outside / "kept.py").unlink()
    assert activity.activity(workspace, now) == linked


def test_an_edit_in_a_submodule_is_work(tmp_path):
    """Bug: the read covered the workspace and its companions but not their submodules, so a
    worker that edited only a submodule's file after its nudge still looked stalled."""
    library = scratch_repo(tmp_path / "library")
    workspace = scratch_repo(tmp_path / "task").resolve()
    add = "submodule", "add", "-q", str(library), "lib"
    git(workspace, "-c", "protocol.file.allow=always", *add)
    git(workspace, "commit", "-q", "-m", "Add the library")
    now, edited = _later()
    _touch(workspace / "lib/README.md", edited)
    assert activity.activity(workspace, now)["workAt"] == edited
    _unsearchable(workspace / "lib", workspace)


def _unsearchable(folder, workspace) -> None:
    """A repository folder that cannot be searched leaves the work unread, never a folder without
    Git that drops out of the read."""
    folder.chmod(0o600)
    try:
        assert activity.activity(workspace, _later()[0]) is None
    finally:
        folder.chmod(0o755)


def test_a_directory_session_file_is_work(tmp_path):
    """Bug: a workspace without Git was never read, so a directory session that wrote its report
    after its nudge still looked stalled."""
    workspace = (tmp_path / "task").resolve()
    (workspace / ".slopmeister-config").mkdir(parents=True)
    now, edited = _later()
    report = workspace / "out/report.md"
    report.parent.mkdir()
    report.write_text("draft\n")
    _touch(report, edited)
    first = activity.activity(workspace, now)
    assert first["workAt"] == edited
    # The task note and the launcher's hidden configuration are not work.
    (workspace / "TASK-1-NOTES.md").write_text("notes\n")
    (workspace / ".slopmeister-config/state.json").write_text("{}\n")
    assert activity.activity(workspace, now)["removed"] == first["removed"]
    report.rename(workspace / "out/final.md")
    renamed = activity.activity(workspace, now)
    assert renamed["removed"] != first["removed"]


def test_renaming_an_untracked_file_changes_the_removed_set(tmp_path):
    """Bug: a rename keeps the file's time and the index, so a worker that only renamed its new
    file after its nudge still looked stalled."""
    workspace = scratch_repo(tmp_path / "task").resolve()
    (workspace / "draft.py").write_text("x = 1\n")
    now, _ = _later()
    before = activity.activity(workspace, now)
    # A rename to an ignored name leaves no file to date, so the set of names carries it.
    (workspace / "draft.py").rename(workspace / "done.py")
    after = activity.activity(workspace, now)
    assert after["removed"] != before["removed"]


@pytest.mark.parametrize("case", ["tracked", "untracked", "directory"])
def test_an_unreadable_folder_leaves_the_work_unread(tmp_path, case):
    """Bug: a file whose folder lost its read permission counted as removed, which reopened the
    stall and sent a second nudge while the file was still there. Git lists the untracked files
    of the other folders and exits 0, so its partial list did the same."""
    workspace = (tmp_path / "task").resolve()
    if case != "directory":
        scratch_repo(workspace)
    folder = workspace / "src"
    folder.mkdir(parents=True)
    (folder / "kept.py").write_text("x = 1\n")
    if case == "tracked":
        git(workspace, "add", "src/kept.py")
    folder.chmod(0)
    try:
        assert activity.activity(workspace, _later()[0]) is None
    finally:
        folder.chmod(0o755)


def test_a_copy_that_keeps_an_older_time_is_work(tmp_path):
    """Bug: copying an older file over a tracked file with its times kept moved neither the index
    nor the file time, so the watch escalated a worker that had edited."""
    workspace = scratch_repo(tmp_path / "task").resolve()
    source = tmp_path / "older.md"
    source.write_text("older text\n")
    _touch(source, 1_000)
    now, _ = _later()
    before = activity.activity(workspace, now)["workAt"]
    # The change time comes from a coarse clock, so the copy waits until the clock moved on.
    while time.time_ns() // 1_000_000 < before + 50:
        time.sleep(0.01)
    shutil.copy2(source, workspace / "README.md")
    assert activity.activity(workspace, now)["workAt"] > before


def test_a_commit_without_a_reflog_is_work(tmp_path):
    """Bug: with reflogs off, committing already staged work moved HEAD but left every file time
    and index entry as it was, so the watch escalated the worker."""
    workspace = scratch_repo(tmp_path / "task").resolve()
    git(workspace, "config", "core.logAllRefUpdates", "false")
    shutil.rmtree(workspace / ".git/logs")
    (workspace / "README.md").write_text("staged\n")
    git(workspace, "add", "README.md")
    now, _ = _later()
    before = activity.activity(workspace, now)
    git(workspace, "commit", "-q", "-m", "Commit the staged work")
    after = activity.activity(workspace, now)
    assert after["removed"] != before["removed"] and after["workAt"] == before["workAt"]


def test_a_repository_without_commits_reads(tmp_path):
    """A new repository has no commit yet, and its files still read as work."""
    workspace = (tmp_path / "task").resolve()
    workspace.mkdir()
    git(workspace, "init", "-q")
    now, edited = _later()
    (workspace / "draft.py").write_text("x = 1\n")
    _touch(workspace / "draft.py", edited)
    assert activity.activity(workspace, now)["workAt"] == edited
