"""Removal refuses unsaved work, active ownership and unsafe paths before mutation."""

import json
import os
from pathlib import Path
import shutil

import pytest

from slopmeister import workspace_removal
from slopmeister.errors import SlopmeisterError
from slopmeister.session.verify import snapshot as delivery_snapshot
from tests.support.repos import git


def test_a_tracked_change_is_removed_only_after_explicit_force(workspace, invoke, snapshot):
    """Bug: a forgotten tracked fix disappears with its worktree."""
    _, worktree, _ = workspace
    (worktree / "README.md").write_text("keep me\n")
    before = snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode != 0 and "uncommitted work" in result.stderr
    assert "README.md" in result.stderr and snapshot(worktree) == before
    forced = invoke(worktree, "--force")
    assert forced.returncode == 0 and not worktree.exists(), forced.stderr


@pytest.mark.parametrize("flag", ["--assume-unchanged", "--skip-worktree"])
def test_a_tracked_change_hidden_from_git_status_still_needs_force(workspace, invoke, flag):
    """Bug: an index flag hides a tracked fix from Git status, so it disappears unasked."""
    _, worktree, _ = workspace
    git(worktree, "update-index", flag, "README.md")
    (worktree / "README.md").write_text("keep me\n")
    assert git(worktree, "status", "--porcelain", "--untracked-files=no").strip() == ""
    result = invoke(worktree)
    assert result.returncode != 0 and '"README.md"' in result.stderr, result.stderr
    assert worktree.exists()


@pytest.mark.parametrize("flag", ["--assume-unchanged", "--skip-worktree"])
def test_a_hidden_executable_bit_change_still_needs_force(workspace, invoke, flag):
    """Bug: the hidden check compares only contents, so a new executable bit disappears."""
    _, worktree, _ = workspace
    git(worktree, "update-index", flag, "README.md")
    (worktree / "README.md").chmod(0o755)
    result = invoke(worktree)
    assert result.returncode != 0 and '"README.md"' in result.stderr, result.stderr
    assert worktree.exists()


@pytest.mark.parametrize(
    ("flag", "later", "removed"),
    [("--skip-worktree", None, True), ("--skip-worktree", "edited\n", False)]
    + [("--assume-unchanged", None, False)],
)
def test_only_a_delivered_copy_may_differ_under_skip_worktree(
    workspace, invoke, flag, later, removed
):
    """Bug: the launcher's delivered copy blocks removal, or its record hides later work."""
    repo, worktree, _ = workspace
    git(worktree, "update-index", flag, "README.md")
    (worktree / "README.md").write_text("delivered copy\n")
    state = repo / ".git/worktrees/scratch/slopmeister-config/state.json"
    saved = json.loads(state.read_text())
    files = {**saved["files"], **delivery_snapshot(worktree, ["README.md"])}
    state.write_text(json.dumps({**saved, "roots": ["README.md"], "files": files}))
    if later:
        (worktree / "README.md").write_text(later)
    result = invoke(worktree)
    assert (result.returncode == 0) is removed and worktree.exists() is not removed, result.stderr


@pytest.mark.parametrize(("edited", "removed"), [(True, False), (False, True)])
def test_a_delivered_root_hides_only_what_the_launcher_delivered(
    workspace, invoke, edited, removed
):
    """Bug: a tracked helper under a delivered root loses its edit without --force."""
    repo, worktree, _ = workspace
    _commit(worktree, "tools/helper", "helper\n")
    git(worktree, "update-index", "--skip-worktree", "tools/helper")
    state = repo / ".git/worktrees/scratch/slopmeister-config/state.json"
    state.write_text(json.dumps({**json.loads(state.read_text()), "roots": ["tools"]}))
    if edited:
        (worktree / "tools/helper").write_text("edited helper\n")
    else:
        (worktree / "tools/helper").unlink()
    result = invoke(worktree)
    assert (result.returncode == 0) is removed and worktree.exists() is not removed, result.stderr
    assert removed or '"tools/helper"' in result.stderr


@pytest.mark.parametrize("flagged", [False, True], ids=["sparse", "assume-unchanged"])
def test_a_clean_sparse_worktree_needs_no_force(workspace, invoke, flagged):
    """Bug: paths a sparse checkout leaves out count as deleted work, also where an
    assume-unchanged flag makes Git show their skip-worktree flag lowercase."""
    _, worktree, _ = workspace
    _commit(worktree, "elsewhere/readme", "elsewhere\n")
    if flagged:
        git(worktree, "update-index", "--assume-unchanged", "elsewhere/readme")
    git(worktree, "sparse-checkout", "set", "keep")
    assert not (worktree / "elsewhere").exists()
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr


def test_a_renamed_file_inside_the_sparse_cone_still_needs_force(workspace, invoke):
    """Bug: a skip-worktree file renamed inside the sparse cone counted as left out by the sparse
    patterns, so removal deleted the rename without --force."""
    _, worktree, _ = workspace
    _commit(worktree, "keep/readme", "keep\n")
    git(worktree, "sparse-checkout", "set", "keep")
    git(worktree, "update-index", "--skip-worktree", "keep/readme")
    (worktree / "keep/readme").rename(worktree / "keep/renamed")
    result = invoke(worktree)
    assert result.returncode != 0 and '"keep/readme"' in result.stderr, result.stderr
    assert (worktree / "keep/renamed").read_text() == "keep\n"


def test_a_tracked_name_that_is_not_utf8_never_blocks_removal(workspace, invoke):
    """Bug: one valid Linux file name breaks removal, also with --force."""
    _, worktree, _ = workspace
    try:
        (worktree / os.fsdecode(b"caf\xe9.txt")).write_text("name\n")
    except OSError, UnicodeEncodeError:
        pytest.skip("this file system refuses a name that is not UTF-8")
    git(worktree, "add", "-A")
    git(worktree, "commit", "-qm", "Add a Latin-1 name")
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr


def test_a_carriage_return_in_a_hidden_name_is_not_read_as_a_newline(workspace, invoke):
    """Bug: text-mode Git output turned a carriage return into a newline, so removal hashed a
    sibling that still held the original bytes and deleted the hidden edit without --force."""
    _, worktree, _ = workspace
    try:
        for name in ("a\rb", "a\nb"):
            (worktree / name).write_text("original\n")
    except OSError:
        pytest.skip("this file system refuses control characters in a name")
    git(worktree, "add", "-A")
    git(worktree, "commit", "-qm", "Add control character names")
    git(worktree, "update-index", "--assume-unchanged", "a\rb")
    (worktree / "a\rb").write_text("keep me\n")
    result = invoke(worktree)
    assert result.returncode != 0, result.stderr
    assert (worktree / "a\rb").read_text() == "keep me\n"


def git_init(path: Path) -> Path:
    git(path.parent, "init", "-q", path.name)
    return path


def drop_head_and_refs(database: Path) -> None:
    """Leave a Git database that Git can no longer read and that names no ref."""
    for name in ("HEAD", "packed-refs"):
        (database / name).unlink(missing_ok=True)
    shutil.rmtree(database / "refs")


def _commit(worktree: Path, name: str, text: str) -> None:
    (worktree / name).parent.mkdir(parents=True, exist_ok=True)
    (worktree / name).write_text(text)
    git(worktree, "add", name)
    git(worktree, "commit", "-qm", f"Add {name}")


def test_untracked_and_ignored_files_never_block_removal(workspace, invoke):
    """Bug: leftovers in a finished worktree end in a rescue question."""
    repo, worktree, _ = workspace
    with (repo / ".git/info/exclude").open("a") as stream:
        stream.write("/ignored-output/\n")
    (worktree / "ignored-output").mkdir()
    (worktree / "ignored-output/unknown.bin").write_text("anything")
    (worktree / "unshipped.txt").write_text("anything")
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr


@pytest.mark.parametrize("phase", ["claimed", "closing", "unknown", "corrupt"])
def test_active_or_unreadable_claim_never_loses_its_workspace(workspace, invoke, snapshot, phase):
    repo, worktree, _ = workspace
    receipt = repo / ".git/worktrees/scratch/slopmeister-config/issue.json"
    receipt.parent.mkdir(exist_ok=True)
    receipt.write_text("{" if phase == "corrupt" else json.dumps({"phase": phase, "issue": 7}))
    before = snapshot(worktree)
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and snapshot(worktree) == before
    assert receipt.is_file()


def test_missing_git_link_does_not_hide_an_active_claim(workspace, invoke, snapshot):
    repo, worktree, _ = workspace
    receipt = repo / ".git/worktrees/scratch/slopmeister-config/issue.json"
    receipt.parent.mkdir(exist_ok=True)
    receipt.write_text(json.dumps({"phase": "claimed", "issue": 7}))
    (worktree / ".git").unlink()
    before = snapshot(worktree)
    refused = invoke(worktree, "--force")
    assert refused.returncode != 0 and "claim" in refused.stderr
    assert snapshot(worktree) == before and receipt.exists()


def test_worktree_local_receipt_cannot_release_the_metadata_claim(workspace, invoke, snapshot):
    """Bug: a worker-created released receipt hid its active claim from both cleanup routes."""
    repo, worktree, _ = workspace
    receipt = repo / ".git/worktrees/scratch/slopmeister-config/issue.json"
    receipt.parent.mkdir(exist_ok=True)
    receipt.write_text(json.dumps({"phase": "claimed", "issue": 7}))
    local = worktree / ".slopmeister-config/issue.json"
    local.parent.mkdir()
    local.write_text(json.dumps({"phase": "released", "issue": 7}))
    with (repo / ".git/info/exclude").open("a") as stream:
        stream.write(".slopmeister-config\n")
    before = snapshot(worktree)
    for flags in ([], ["--force"]):
        result = invoke(worktree, *flags)
        assert result.returncode != 0 and "claim" in result.stderr
        assert snapshot(worktree) == before and receipt.exists()


def test_detached_commits_require_explicit_loss_confirmation(workspace, invoke, snapshot):
    """Bug: clean detached commits became unreachable when their only worktree was removed."""
    repo, worktree, _ = workspace
    git(worktree, "checkout", "--detach", "-q")
    git(worktree, "commit", "--allow-empty", "-q", "-m", "Detached")
    before = snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode != 0 and "detached" in result.stderr
    assert snapshot(worktree) == before
    assert invoke(worktree, "--force").returncode == 0
    assert not worktree.exists() and "scratch" in git(repo, "branch", "--list")


@pytest.mark.parametrize("kind", ["leaf", "managed-root"])
def test_symlinked_managed_paths_do_not_unlock_or_delete_targets(workspace, invoke, snapshot, kind):
    repo, worktree, _ = workspace
    before = snapshot(worktree)
    alias = repo / ".worktrees/link"
    if kind == "managed-root":
        moved = repo / "real-worktrees"
        worktree.parent.rename(moved)
        worktree.parent.symlink_to(moved, target_is_directory=True)
        alias = worktree
        target = moved / "scratch"
    else:
        alias.symlink_to(worktree, target_is_directory=True)
        target = worktree
    result = invoke(alias, "--force")
    assert result.returncode != 0 and "symlink" in result.stderr
    assert snapshot(target) == before


def test_slot_is_routed_by_name_without_removing_its_workspace(workspace, invoke, snapshot):
    _, worktree, _ = workspace
    (worktree / ".slot.env").write_text("SLOT=1\nSLOT_TARGET=slopmeister\nSLOT_NAME=scratch\n")
    before = snapshot(worktree)
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and "slot:down" in result.stderr
    assert "slopmeister scratch" in result.stderr and snapshot(worktree) == before


@pytest.mark.parametrize("kind", ["same-name", "corrupt"])
def test_unrelated_slot_state_cannot_block_a_plain_workspace(workspace, invoke, kind):
    """Bug: a foreign same-name allocation or malformed unrelated record blocked plain removal."""
    _, worktree, env = workspace
    state = Path(env["SLOT_STATE_DIR"]) / "other-slot3/.slot.env"
    state.parent.mkdir(parents=True)
    state.write_text(
        "bad" if kind == "corrupt" else "SLOT=3\nSLOT_TARGET=other\nSLOT_NAME=scratch\n"
    )
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr
    assert state.exists()


@pytest.mark.parametrize("flag", ["--force", "--self"])
def test_saved_slot_allocation_refuses_when_its_local_file_is_lost(
    workspace, invoke, snapshot, flag, monkeypatch
):
    """Bug: losing the local allocation let plain removal strand the saved slot resources."""
    repo, worktree, _ = workspace
    state = repo / ".git/worktrees/scratch/slopmeister-config/state.json"
    state.parent.mkdir(exist_ok=True)
    state.write_text(json.dumps({"allocation": ".slot.env", "plot": "slopmeister"}))
    before = snapshot(worktree)
    if flag == "--self":
        monkeypatch.setattr(workspace_removal.down, "calling_worker", lambda *_: None)
        monkeypatch.setattr(
            workspace_removal.down, "detach", lambda *_: pytest.fail("shutdown was reached")
        )
        with pytest.raises(SlopmeisterError) as refusal:
            workspace_removal.main(["--self", "--", str(worktree)])
        assert "slot:down" in str(refusal.value)
    else:
        result = invoke(worktree, flag)
        assert result.returncode != 0 and "slot:down" in result.stderr
    assert snapshot(worktree) == before and state.exists()


def test_git_lock_is_not_overridden_by_confirmation(workspace, invoke, snapshot):
    repo, worktree, _ = workspace
    git(repo, "worktree", "lock", str(worktree))
    before = snapshot(worktree)
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and "locked" in result.stderr
    assert snapshot(worktree) == before and "locked" in git(repo, "worktree", "list", "--porcelain")


def test_git_lock_refuses_self_cleanup_before_caller_shutdown(workspace, invoke, snapshot):
    """Bug: self-cleanup stopped its worker before discovering a Git lock."""
    repo, worktree, _ = workspace
    git(repo, "worktree", "lock", str(worktree))
    before = snapshot(worktree)
    result = invoke(worktree, "--self", "--force")
    assert result.returncode != 0 and "locked" in result.stderr
    assert snapshot(worktree) == before


@pytest.mark.parametrize("census", ["occupied", "failed"])
def test_worker_or_failed_census_refuses_before_deletion(workspace, invoke, snapshot, census):
    _, worktree, env = workspace
    binaries = Path(env["PATH"].split(":")[0])
    script = "#!/bin/sh\nexit 1\n"
    if census == "occupied":
        script = """#!/bin/sh
case "$*" in
  '-ww -axo pid=,tty=,comm=') echo '123456 ?? codex' ;;
  '-ww -p 123456 -o pid=,stat=,lstart=,comm=') echo '123456 S started codex' ;;
  '-ww -p 123456 -o pid=,args=') echo '123456 codex' ;;
esac
"""
        (binaries / "lsof").write_text(f"#!/bin/sh\nprintf 'p123456\\nn%s\\n' '{worktree}'\n")
        (binaries / "lsof").chmod(0o755)
    (binaries / "ps").write_text(script)
    before = snapshot(worktree)
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and snapshot(worktree) == before
    assert "occup" in result.stderr or "inspection" in result.stderr


@pytest.mark.parametrize("where", ["workspace", "metadata"])
def test_a_submodule_database_elsewhere_in_the_workspace_guards_its_only_commit(
    workspace, invoke, where
):
    """Bug: a registered submodule whose .git link named a database elsewhere in the workspace,
    or in its Git metadata outside the modules folder, lost a recorded commit only that database
    held, because removal checked only a .git folder."""
    _, worktree, _ = workspace
    metadata = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip())
    database = (worktree if where == "workspace" else metadata) / "subdb"
    _separate_submodule(worktree, database)
    _commit(worktree / "sub", "README.md", "keep me\n")
    git(worktree, "commit", "-qam", "Record a local submodule commit")
    result = invoke(worktree)
    name = '"sub"' if where == "workspace" else '"subdb"'
    assert result.returncode != 0 and result.stderr.count(name) == 1, result.stderr
    assert database.is_dir()


@pytest.mark.parametrize("work", ["staged", "stashed"])
def test_a_forced_retry_removes_a_submodule_with_a_separate_database(workspace, invoke, work):
    """Bug: the forced retry that the refusal names refused again for a registered submodule
    whose database lay elsewhere in the workspace, because only the modules folder counted."""
    _, worktree, _ = workspace
    sub = _separate_submodule(worktree, worktree / "subdb")
    (sub / "README.md").write_text("keep me\n")
    git(sub, "add", "README.md")
    if work == "stashed":
        git(sub, "stash", "-q")
    assert invoke(worktree).returncode != 0
    result = invoke(worktree, "--force")
    assert result.returncode == 0 and not worktree.exists(), result.stderr


def _separate_submodule(worktree: Path, database: Path) -> Path:
    inner = worktree.parent.parent.parent / "inner"
    _commit(git_init(inner), "README.md", "inner\n")
    git(worktree, "clone", "-q", "--separate-git-dir", str(database), str(inner), "sub")
    git(worktree, "-c", "protocol.file.allow=always", "submodule", "add", "-q", str(inner), "sub")
    return worktree / "sub"
