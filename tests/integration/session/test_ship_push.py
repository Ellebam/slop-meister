"""The push-only helper pushes a session's own HEAD to its recorded branch on any forge."""

import json
import subprocess

import pytest

from slopmeister.session.ship import check_configuration
from tests.integration.install.installer_helpers import environment, install, project, worktree
from tests.support.repos import git, scratch_repo
from tests.support.ship_push import Pushed, pushed, remote_head
from tests.support.trees import write


@pytest.fixture
def session(tmp_path):
    return pushed(tmp_path)


def ship(current: Pushed, *args: str) -> subprocess.CompletedProcess[str]:
    entry = current.workspace / ".claude/skills/deliver/scripts/deliver.py"
    return subprocess.run(
        ["python3", str(entry), "--push-only", "--cwd", str(current.workspace), *args],
        cwd=current.workspace,
        env=current.env,
        capture_output=True,
        text=True,
        timeout=60,
    )


def test_tracer_pushes_head_to_the_recorded_branch(session):
    result = ship(session)
    assert result.returncode == 0, result.stderr
    head = git(session.workspace, "rev-parse", "HEAD").strip()
    assert json.loads(result.stdout) == dict(sha=head, branch="shop-t", pushed=True)
    assert remote_head(session.origin, "refs/heads/shop-t") == head
    assert remote_head(session.origin, "refs/heads/shop-t-2") == ""


def test_rerun_writes_nothing(session):
    assert ship(session).returncode == 0
    result = ship(session)
    assert result.returncode == 0 and json.loads(result.stdout)["pushed"] is False


def test_rewritten_history_is_never_forced(session):
    """Bug: the push-only path overwrites someone else's commits on the merge request branch."""
    other = git(session.workspace, "commit-tree", "-m", "Elsewhere", "HEAD~1^{tree}").strip()
    git(session.workspace, "push", "-q", "origin", other + ":refs/heads/shop-t", "--force")
    result = ship(session)
    assert result.returncode == 1 and "git push --no-follow-tags failed" in result.stderr
    assert remote_head(session.origin, "refs/heads/shop-t") == other


@pytest.mark.parametrize("change", ["default", "origin", "clone", "switched"])
def test_refused_targets_push_nothing(session, tmp_path, change):
    """Bug: an approval-free push lands on the default branch, another remote, a foreign clone or
    another branch's HEAD."""
    before = git(session.origin, "for-each-ref").strip()
    current = session
    if change == "default":
        git(session.origin, "symbolic-ref", "HEAD", "refs/heads/shop-t")
        expected = "default branch"
    elif change == "origin":
        moved = tmp_path / "moved.git"
        git(session.origin, "clone", "-q", "--bare", str(session.origin), str(moved))
        git(session.workspace, "remote", "set-url", "origin", str(moved))
        expected = "saved single repository"
    elif change == "switched":
        git(session.workspace, "switch", "-q", "-c", "other")
        expected = "task branch changed"
    else:
        clone = tmp_path / "clone"
        git(tmp_path, "clone", "-q", "-b", "shop-t", str(session.origin), str(clone))
        current = Pushed(clone, session.origin, session.env)
        expected = "outside its session"
    entry = session.workspace / ".claude/skills/deliver/scripts/deliver.py"
    result = subprocess.run(
        ["python3", str(entry), "--push-only", "--cwd", str(current.workspace)],
        env=session.env, capture_output=True, text=True, timeout=60,
    )  # fmt: skip
    assert result.returncode == 1 and expected in result.stderr, result.stderr
    assert git(session.origin, "for-each-ref").strip() == before


def test_main_is_refused_when_the_remote_defaults_to_another_branch(tmp_path):
    """Bug: a session recorded to push to main fast-forwards it when the remote default differs."""
    session = pushed(tmp_path, "main")
    git(session.origin, "branch", "trunk", "main")
    git(session.origin, "symbolic-ref", "HEAD", "refs/heads/trunk")
    before = git(session.origin, "for-each-ref").strip()
    result = ship(session)
    assert result.returncode == 1 and "push branch is main" in result.stderr, result.stderr
    assert git(session.origin, "for-each-ref").strip() == before


def test_origin_with_two_urls_at_launch_pushes_nothing(tmp_path):
    """Bug: a second origin URL receives the push although its default branch is the target."""
    second = tmp_path / "second.git"
    second.mkdir()
    git(second, "init", "-q", "--bare", "-b", "shop-t")
    env = environment(tmp_path)
    origin = tmp_path / "origin.git"
    origin.mkdir()
    git(origin, "init", "-q", "--bare", "-b", "main")
    repo = project(tmp_path / "project")
    git(repo, "remote", "add", "origin", str(origin))
    git(repo, "push", "-q", "origin", "main", "main:shop-t")
    git(second, "fetch", "-q", str(origin), "shop-t:shop-t")
    git(repo, "remote", "set-url", "--add", "origin", str(second))
    workspace = worktree(repo, "shop-t-2")
    install(env, "--prepare", "example-app", str(workspace), "--push-branch", "shop-t")
    (workspace / "app.txt").write_text("changed\n")
    git(workspace, "commit", "-qam", "Change app")
    before = git(second, "for-each-ref").strip()
    result = ship(Pushed(workspace, origin, env))
    assert result.returncode == 1 and "saved single repository" in result.stderr, result.stderr
    assert git(second, "for-each-ref").strip() == before


def test_missing_recorded_branch_is_created_once_and_nothing_else(session):
    """Bug: a first push of the recorded branch needs an operator prompt, or the helper creates
    the local branch's name instead of the recorded one."""
    git(session.origin, "update-ref", "-d", "refs/heads/shop-t")
    before = git(session.origin, "for-each-ref").strip()
    first, second = ship(session), ship(session)
    assert first.returncode == 0 and second.returncode == 0, first.stderr + second.stderr
    head = git(session.workspace, "rev-parse", "HEAD").strip()
    assert json.loads(first.stdout)["pushed"] is True
    assert json.loads(second.stdout)["pushed"] is False
    after = git(session.origin, "for-each-ref").strip().splitlines()
    assert sorted(after) == sorted([*before.splitlines(), f"{head} commit\trefs/heads/shop-t"])


def test_dev_tag_at_head_is_pushed_once(session):
    git(session.workspace, "tag", "-a", "-m", "dev", "0.2.1-dev1")
    first, second = ship(session, "--tag", "0.2.1-dev1"), ship(session, "--tag", "0.2.1-dev1")
    assert first.returncode == 0 and second.returncode == 0, first.stderr + second.stderr
    assert json.loads(first.stdout)["tag_pushed"] is True
    assert json.loads(second.stdout)["tag_pushed"] is False
    local = git(session.workspace, "rev-parse", "refs/tags/0.2.1-dev1").strip()
    assert remote_head(session.origin, "refs/tags/0.2.1-dev1") == local


@pytest.mark.parametrize("case", ["release", "elsewhere", "moved"])
def test_refused_tags_push_nothing(session, case):
    """Bug: the approval-free path publishes a release or moves a published tag."""
    name = "1.0.0" if case == "release" else "0.2.1-dev1"
    git(session.workspace, "tag", name, "HEAD~1" if case == "elsewhere" else "HEAD")
    if case == "moved":
        git(session.workspace, "push", "-q", "origin", "HEAD~1:refs/tags/" + name)
    before = git(session.origin, "for-each-ref").strip()
    result = ship(session, "--tag", name)
    reason = dict(release="pre-release", elsewhere="not point at HEAD", moved="never moved")
    assert result.returncode == 1 and reason[case] in result.stderr, result.stderr
    assert git(session.origin, "for-each-ref").strip() == before


def test_push_only_takes_no_pr_options(session):
    """Bug: the approval-free entry opens a PR as well."""
    result = ship(session, "--title", "Task")
    assert result.returncode == 2 and "takes no PR options" in result.stderr


@pytest.mark.parametrize("name", ["-x", "a..b", "shop t"])
def test_invalid_push_branch_is_refused_at_preparation(tmp_path, name):
    env = environment(tmp_path)
    workspace = worktree(project(tmp_path / "project"), "shop-t-2")
    result = install(
        env, "--prepare", "example-app", str(workspace), "--push-branch=" + name, ok=False
    )
    assert "push branch is not a valid branch name" in result.stderr


def _main_takes_links(session: Pushed, tmp_path) -> None:
    """Main gains tracked skill links, the task branch merges them, then main moves on."""
    upstream = tmp_path / "upstream"
    git(tmp_path, "clone", "-q", str(session.origin), str(upstream))
    for skill in ("sow", "only-repo"):
        write(upstream, f"shared/{skill}.md", f"repository {skill}\n")
        link = upstream / ".agents/skills" / skill / "SKILL.md"
        link.parent.mkdir(parents=True)
        link.symlink_to(f"../../../shared/{skill}.md")
    git(upstream, "add", "-f", ".")
    git(upstream, "commit", "-qm", "Track skill links")
    git(upstream, "push", "-q", "origin", "main")
    git(session.workspace, "fetch", "-q", "origin", "main")
    git(session.workspace, "merge", "-q", "--no-edit", "FETCH_HEAD")
    write(upstream, "later.txt", "later\n")
    git(upstream, "add", "later.txt")
    git(upstream, "commit", "-qm", "Move main on")
    git(upstream, "push", "-q", "origin", "main")


def test_tracked_links_merged_after_launch_ship(session, tmp_path):
    """Bug: the deliver helper refuses tracked in-repository links the branch took from main."""
    delivered = (session.workspace / ".agents/skills/sow/SKILL.md").read_bytes()
    _main_takes_links(session, tmp_path)
    result = ship(session)
    assert result.returncode == 0, result.stderr
    head = git(session.workspace, "rev-parse", "HEAD").strip()
    assert remote_head(session.origin, "refs/heads/shop-t") == head
    assert (session.workspace / ".agents/skills/sow/SKILL.md").read_bytes() == delivered
    assert git(session.workspace, "status", "--porcelain") == ""


def test_own_configuration_commit_still_refuses(session, tmp_path):
    """Bug: inheriting configuration from main also lets the session ship its own change to it."""
    _main_takes_links(session, tmp_path)
    write(session.workspace, ".agents/skills/mine/SKILL.md", "session skill\n")
    git(session.workspace, "add", "-f", ".agents/skills/mine/SKILL.md")
    git(session.workspace, "commit", "-qm", "Add own skill")
    before = git(session.origin, "for-each-ref").strip()
    result = ship(session)
    assert result.returncode == 1
    assert "delivered session configuration changed in the commit" in result.stderr
    assert git(session.origin, "for-each-ref").strip() == before


def _delete(repo, kept: str) -> None:
    """Rename detection would pair this deletion with main's identical copy and hide it."""
    git(repo, "rm", "-q", kept)


def _revert(repo, kept: str) -> None:
    """The launch baseline holds this content, so a diff from the launch alone shows nothing."""
    write(repo, kept, "same skill\n")
    git(repo, "add", "-f", kept)


def _decoy(repo, kept: str) -> None:
    """A longer remote ref ending in refs/heads/main, at HEAD, must not stand in for main."""
    write(repo, kept, "session skill\n")
    git(repo, "add", "-f", kept)
    git(repo, "commit", "-qm", "Change the skill")
    git(repo, "push", "-q", "origin", "HEAD:refs/heads/a/refs/heads/main")


@pytest.mark.parametrize("change", [_delete, _revert, _decoy])
def test_own_change_against_main_still_refuses(tmp_path, change):
    """Bug: the guard misses a session change to a root that differs from the remote default."""
    repo = scratch_repo(tmp_path / "project")
    kept, copy = ".agents/skills/kept/SKILL.md", ".agents/skills/copy/SKILL.md"
    write(repo, kept, "same skill\n")
    git(repo, "add", "-f", kept)
    git(repo, "commit", "-qm", "Track a skill")
    baseline = git(repo, "rev-parse", "HEAD").strip()
    git(repo, "branch", "task")
    write(repo, copy, "same skill\n")
    if change is _revert:
        write(repo, kept, "newer skill\n")
    git(repo, "add", "-f", ".agents")
    git(repo, "commit", "-qm", "Change skills on main")
    git(repo, "clone", "-q", "--bare", ".", str(tmp_path / "origin.git"))
    git(repo, "remote", "add", "origin", str(tmp_path / "origin.git"))
    git(repo, "switch", "-q", "task")
    git(repo, "merge", "-q", "--no-edit", "main")
    change(repo, kept)
    git(repo, "commit", "-qm", "Session change", "--allow-empty")
    with pytest.raises(ValueError, match="delivered session configuration changed"):
        check_configuration(repo, {"roots": [".agents"], "baseline": baseline}, "main")
