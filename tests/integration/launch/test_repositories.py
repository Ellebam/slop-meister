"""One launched task consumes its initial and later repository worktrees together."""

import json
from pathlib import Path
import shlex
import subprocess

import pytest

from slopmeister import repositories
from slopmeister.session import repositories as saved
from slopmeister.spine import candidate
from tests.integration.launch.helpers import CLI, declare, launch, machine, target
from tests.support.repos import git


@pytest.fixture
def prepared_primary(tmp_path, monkeypatch):
    world = machine(tmp_path)
    declare(tmp_path / "plots", "example-app", "committed")
    app = target(tmp_path / "app")
    launch(world, str(app), "example-app", "example-app-attach")
    for key, value in world.env.items():
        monkeypatch.setenv(key, value)
    return world, app / ".worktrees/example-app-attach"


@pytest.fixture(params=[False, True], ids=["before-prepare", "after-prepare"])
def interrupted_install(monkeypatch, prepared_primary, changed, request):
    _, primary = prepared_primary
    original = repositories.prepare
    destination = primary / ".slopmeister-repos/service"
    after_prepare = request.param

    def fail(request):
        if request.action == "--prepare":
            if after_prepare:
                original(request)
            if changed == "file":
                (destination / "new-work.txt").write_text("preserve this\n")
            if changed == "commit":
                git(destination, "commit", "--allow-empty", "-qm", "Preserve new commit")
            raise ValueError("fixture install refused")
        return original(request)

    monkeypatch.setattr(repositories, "prepare", fail)
    return original, primary


def test_launch_and_late_addition_run_one_path_across_three_repositories(tmp_path):
    world = machine(tmp_path)
    declare(tmp_path / "plots", "example-app", "committed")
    sources = [target(tmp_path / name) for name in ("entry", "processor", "storage")]
    for repo, value in zip(sources, ("entry", "process", "store"), strict=True):
        (repo / "value.txt").write_text(value)
        git(repo, "add", "value.txt")
        git(repo, "commit", "-qm", "Seed input")
    launch(
        world,
        str(sources[0]),
        "example-app",
        "example-app-path",
        "--repository",
        str(sources[1]),
        kickoff="Mode: spine\n\nRead the complete path across the repositories.",
    )
    primary = sources[0] / ".worktrees/example-app-path"
    command_before = (world.state / "example-app-path.command").read_bytes()
    added = subprocess.run(
        [str(CLI), "repository", "add", "--workspace", str(primary), "--repo", str(sources[2])],
        env=world.env,
        capture_output=True,
        text=True,
        timeout=60,
    )
    assert added.returncode == 0, added.stdout + added.stderr
    assert (world.state / "example-app-path.command").read_bytes() == command_before
    members = [primary, *(primary / ".slopmeister-repos" / p.name for p in sources[1:])]
    for member in members:
        assert git(member, "branch", "--show-current").strip() == "example-app-path"
        (member / "value.txt").write_text((member / "value.txt").read_text().upper())
    consumer = (
        "from pathlib import Path; import sys; "
        "print(' -> '.join((Path(p)/'value.txt').read_text() for p in sys.argv[1:]))"
    )
    result = subprocess.run(
        ["python3", "-c", consumer, *map(str, members)],
        env=world.env,
        capture_output=True,
        text=True,
        check=True,
        timeout=10,
    )
    assert result.stdout.strip() == "ENTRY -> PROCESS -> STORE"
    metadata = Path(git(primary, "rev-parse", "--absolute-git-dir").strip())
    state = json.loads((metadata / "slopmeister-config/state.json").read_text())
    assert [row["worktree"] for row in state["repositories"]] == list(map(str, members))
    assert all(
        row["plot"] == "example-app" and row["commit"] == "allow" for row in state["repositories"]
    )
    assert git(primary, "status", "--porcelain", "--untracked-files=all").splitlines() == [
        " M value.txt"
    ]
    for repo, value in zip(sources, ("entry", "process", "store"), strict=True):
        assert (repo / "value.txt").read_text() == value


@pytest.mark.parametrize("changed", ["clean", "file", "commit"])
@pytest.mark.parametrize("empty", [False, True], ids=["committed", "unborn"])
def test_failed_add_restores_membership_unless_new_work_appeared(
    tmp_path, monkeypatch, interrupted_install, changed, empty
):
    original, primary = interrupted_install
    repo = tmp_path / "service"
    if empty:
        repo.mkdir()
        git(repo, "init", "-qb", "main")
    else:
        target(repo)
    destination = primary / ".slopmeister-repos/service"
    with pytest.raises(ValueError, match="fixture install refused"):
        repositories.add(primary, repo)
    state = saved.read(primary)
    if changed != "clean":
        assert state["repositories"][-1]["status"] == "pending"
        assert destination.is_dir()
        if changed == "file":
            assert (destination / "new-work.txt").read_text() == "preserve this\n"
        else:
            assert git(destination, "log", "-1", "--format=%s").strip() == "Preserve new commit"
    else:
        assert not destination.exists() and len(saved.members(primary)) == 1
        assert not git(repo, "for-each-ref", f"refs/heads/{primary.name}").strip()
        monkeypatch.setattr(repositories, "prepare", original)
        repositories.add(primary, repo)
        assert len(saved.members(primary)) == 2


def test_add_starts_from_fetched_default_without_moving_local_checkout(tmp_path, prepared_primary):
    world, primary = prepared_primary
    upstream = target(tmp_path / "upstream")
    origin, repo = tmp_path / "origin.git", tmp_path / "service"
    git(upstream, "clone", "--bare", ".", str(origin))
    git(upstream, "clone", str(origin), str(repo))
    git(repo, "checkout", "-qb", "local-feature")
    (repo / "local.txt").write_text("local feature\n")
    git(repo, "add", "local.txt")
    git(repo, "commit", "-qm", "Keep local feature")
    local = git(repo, "rev-parse", "HEAD").strip()
    (upstream / "value.txt").write_text("fresh default\n")
    git(upstream, "add", "value.txt")
    git(upstream, "commit", "-qm", "Advance default")
    git(upstream, "push", str(origin), "main")
    expected = git(upstream, "rev-parse", "HEAD").strip()
    added = subprocess.run(
        [str(CLI), "repository", "add", "--workspace", str(primary), "--repo", str(repo)],
        env=world.env,
        capture_output=True,
        text=True,
        timeout=60,
    )
    assert added.returncode == 0, added.stdout + added.stderr
    member = primary / ".slopmeister-repos/service"
    assert git(member, "rev-parse", "HEAD").strip() == expected
    assert (member / "value.txt").read_text() == "fresh default\n"
    assert not (member / "local.txt").exists()
    assert git(repo, "rev-parse", "HEAD").strip() == local
    assert git(repo, "branch", "--show-current").strip() == "local-feature"
    assert len(saved.members(primary)) == 2


@pytest.mark.parametrize("remote", [False, True], ids=["local", "empty-origin"])
def test_empty_add_can_freeze_before_first_product_commit(tmp_path, prepared_primary, remote):
    _, primary = prepared_primary
    repo = tmp_path / "empty"
    if remote:
        origin = tmp_path / "origin.git"
        git(tmp_path, "init", "--bare", "-qb", "main", str(origin))
        git(tmp_path, "clone", str(origin), str(repo))
    else:
        repo.mkdir()
        git(repo, "init", "-qb", "main")
    row = repositories.add(primary, repo)
    member = Path(row["worktree"])
    assert git(member, "branch", "--show-current").strip() == primary.name
    assert not git(repo, "for-each-ref").strip()
    assert len(saved.members(primary)) == 2
    (member / "product.txt").write_text("first product\n")
    frozen = candidate.freeze(primary, primary.name)
    copied = candidate.materialize(frozen, tmp_path / "review")
    assert (copied / ".slopmeister-repos/empty/product.txt").read_text() == "first product\n"
    assert not git(repo, "for-each-ref").strip()
    git(member, "add", "product.txt")
    git(member, "commit", "-qm", "Create product")
    assert candidate.verify_commit(frozen, "HEAD") == git(primary, "rev-parse", "HEAD").strip()
    assert git(member, "rev-list", "--count", "HEAD").strip() == "1"


def test_unrecorded_source_location_still_requires_matching_delivery(tmp_path, prepared_primary):
    _, primary = prepared_primary
    repo = target(tmp_path / "service")
    state = saved.read(primary)
    state["source_identity"] = "older source"
    state.pop("source_root")
    saved.save(saved.state_path(primary), state)
    with pytest.raises(ValueError, match="session delivery differs"):
        repositories.add(primary, repo)
    assert not (primary / saved.DIRECTORY / repo.name).exists()


@pytest.mark.parametrize("problem", ["missing-default", "unreachable"])
def test_remote_start_refusal_names_source_and_restores_membership(
    tmp_path, prepared_primary, problem
):
    _, primary = prepared_primary
    repo, origin = [target(tmp_path / name) for name in ("service", "origin")]
    git(repo, "remote", "add", "origin", str(origin))
    if problem == "missing-default":
        git(origin, "symbolic-ref", "HEAD", "refs/heads/missing")
    else:
        git(repo, "remote", "set-url", "origin", str(tmp_path / "absent"))
    with pytest.raises(ValueError, match=f"cannot select companion start in {repo}"):
        repositories.add(primary, repo)
    assert len(saved.members(primary)) == 1
    assert not (primary / ".slopmeister-repos/service").exists()
    assert not git(repo, "for-each-ref", f"refs/heads/{primary.name}").strip()


@pytest.mark.parametrize("changed", ["clean"])
def test_failed_remote_add_removes_its_unchanged_branch_ahead_of_local_head(
    tmp_path, interrupted_install
):
    _, primary = interrupted_install
    repo, origin = [target(tmp_path / name) for name in ("service", "origin")]
    (origin / "fresh.txt").write_text("fresh default\n")
    git(origin, "add", "fresh.txt")
    git(origin, "commit", "-qm", "Advance default")
    git(repo, "remote", "add", "origin", str(origin))
    local = git(repo, "rev-parse", "HEAD").strip()
    with pytest.raises(ValueError, match="fixture install refused"):
        repositories.add(primary, repo)
    assert len(saved.members(primary)) == 1
    assert not (primary / ".slopmeister-repos/service").exists()
    assert not git(repo, "for-each-ref", f"refs/heads/{primary.name}").strip()
    assert git(repo, "rev-parse", "HEAD").strip() == local


def test_permission_change_during_add_leaves_no_registered_member(
    tmp_path, prepared_primary, monkeypatch
):
    _, primary = prepared_primary
    repo = target(tmp_path / "service")
    prepare = repositories.prepare

    def changed(request):
        if request.action == "--prepare":
            declare(tmp_path / "plots", "example-app", "committed", commit="deny")
        return prepare(request)

    monkeypatch.setattr(repositories, "prepare", changed)
    with pytest.raises(ValueError, match="plot permissions changed"):
        repositories.add(primary, repo)
    assert len(saved.members(primary)) == 1
    assert not (primary / saved.DIRECTORY / repo.name).exists()


def test_changed_delivery_prints_quoted_retry_without_creating_member(tmp_path, prepared_primary):
    _, primary = prepared_primary
    repo = target(tmp_path / "service with spaces;$(false)")
    state = saved.read(primary)
    state["source_identity"] = "older source"
    state.pop("source_root", None)
    saved.save(saved.state_path(primary), state)
    with pytest.raises(ValueError, match="session delivery differs") as refused:
        repositories.add(primary, repo)
    lines = str(refused.value).splitlines()
    command = shlex.split(
        next(
            line.removeprefix("Retry from a matching checkout: ")
            for line in lines
            if line.startswith("Retry from a matching checkout: ")
        )
    )
    assert command[1:] == ["repository", "add", "--workspace", str(primary), "--repo", str(repo)]
    assert command[0].endswith("bin/slopmeister")
    assert "matching the launch source and permissions" in str(refused.value)
    assert not (primary / ".slopmeister-repos" / repo.name).exists()
    assert len(saved.members(primary)) == 1
    assert not git(repo, "for-each-ref", f"refs/heads/{primary.name}").strip()


def test_a_companion_of_a_housekeeping_session_gets_no_standing_grant(tmp_path, monkeypatch):
    """Bug: a companion added to a weekly housekeeping session received the standing Night mode
    grant its primary lacks."""
    world = machine(tmp_path)
    declare(tmp_path / "plots", "example-app", "committed", unattended="true")
    app = target(tmp_path / "app")
    launch(world, str(app), "example-app", "example-app-attach", "--weekly-housekeeping")
    for key, value in world.env.items():
        monkeypatch.setenv(key, value)
    primary = app / ".worktrees/example-app-attach"
    assert saved.read(primary)["night_mode"] is False
    repo = target(tmp_path / "service")
    repositories.add(primary, repo)
    companion = primary / saved.DIRECTORY / repo.name
    member = saved.read(companion)
    assert member["weekly_housekeeping"] is True and member["night_mode"] is False
    for agreement in ("AGENTS.md", "CLAUDE.md"):
        assert "standing Night mode grant" not in (companion / agreement).read_text()


def test_an_ask_first_session_refuses_a_companion_after_the_plot_opts_in(
    tmp_path, prepared_primary
):
    """Bug: a plot that opted in after launch gave an ask-first worker a bypass companion."""
    _, primary = prepared_primary
    declare(tmp_path / "plots", "example-app", "committed", unattended="true")
    repo = target(tmp_path / "service")
    with pytest.raises(ValueError, match="plot permissions changed"):
        repositories.add(primary, repo)
    assert len(saved.members(primary)) == 1
    assert not (primary / saved.DIRECTORY / repo.name).exists()


def test_an_ask_first_primary_saved_before_the_opt_in_keys_still_adds_a_companion(
    tmp_path, prepared_primary
):
    """Bug: a primary launched before the opt-in keys existed saved neither key, and adding an
    ask-first companion after the upgrade failed as changed plot permissions."""
    _, primary = prepared_primary
    state = saved.read(primary)
    del state["unattended"], state["night_mode"]
    saved.save(saved.state_path(primary), state)
    repo = target(tmp_path / "service")
    repositories.add(primary, repo)
    member = saved.read(primary / saved.DIRECTORY / repo.name)
    assert member["unattended"] is False and member["night_mode"] is False


def test_add_refuses_a_primary_off_its_session_branch(tmp_path, prepared_primary):
    """Bug: add saved the branch a worker had switched to, so redispatch could never pass."""
    world, primary = prepared_primary
    service = target(tmp_path / "service")
    git(primary, "switch", "-qc", "fix/topic")
    result = subprocess.run(
        [str(CLI), "repository", "add", "--workspace", str(primary), "--repo", str(service)],
        env=world.env, capture_output=True, text=True, timeout=60,
    )  # fmt: skip
    assert result.returncode == 1
    assert "session branch example-app-attach" in result.stdout and "--push-branch" in result.stdout
    assert not (primary / saved.DIRECTORY / service.name).exists()
    assert not git(service, "for-each-ref", "refs/heads/fix/topic")


def test_session_saved_on_another_branch_redispatches_after_recovery(
    tmp_path, prepared_primary, monkeypatch
):
    """Bug: once add saved another branch, redispatch refused on either branch."""
    world, primary = prepared_primary
    service = target(tmp_path / "service")
    args = [str(primary.parents[1]), "example-app", "example-app-attach"]
    git(primary, "switch", "-qc", "fix/topic")
    monkeypatch.setattr(repositories, "_on_session_branch", lambda *args: None)
    repositories.add(primary, service)
    refused = launch(world, *args, "--redispatch", ok=False)
    assert "must have branch example-app-attach" in refused.stderr
    assert "recovery.md, Another branch checked out" in refused.stderr
    old = git(primary, "show-ref", "--verify", "--hash", "refs/heads/example-app-attach").strip()
    git(primary, "merge-base", "--is-ancestor", old, "HEAD")
    git(primary, "update-ref", "refs/heads/example-app-attach", "HEAD", old)
    git(primary, "switch", "-q", "example-app-attach")
    launch(world, *args, "--redispatch")
    assert [row["branch"] for row in saved.members(primary)] == ["fix/topic", "fix/topic"]
    git(primary / saved.DIRECTORY / service.name, "switch", "-qc", "example-app-attach")
    with pytest.raises(ValueError, match="identity or permission changed"):
        saved.members(primary)
