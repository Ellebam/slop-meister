"""Redispatch adopts a prepared workspace as it is, or refuses without repairing anything.

The one repair puts the delivered copies back where Git wrote tracked in-repository
configuration after launch, as the launch itself would have done."""

from dataclasses import dataclass
from pathlib import Path
import subprocess
import uuid

import pytest

from slopmeister.launch import cli, closure, native_check
from slopmeister.launch import workspace as launch_workspace
from slopmeister.launch.model import Stop
from slopmeister.removal import remove_tree
from slopmeister.session import launch_identity
from tests.integration.launch.helpers import (
    CLI,
    Machine,
    codex_writable,
    declare,
    launch,
    launch_here,
    machine,
    snapshot,
    target,
    temporary_roots,
)
from tests.support.repos import git

PLOTS = {
    "inject": "example-client",
    "committed": "slopmeister",
    "seed": "example-app",
    "directory": "example-client",
}
CONFIG_REFUSED = "config-install:"


@dataclass
class Scene:
    world: Machine
    wt: Path
    args: list[str]


def _prepared(tmp_path: Path, mode: str, tool: str = "claude") -> Scene:
    world = machine(tmp_path)
    plot = PLOTS[mode]
    plots = declare(tmp_path / "declared", plot, "-" if mode == "directory" else mode)
    world.env["PLOT_DECLARATIONS"] = str(plots)
    name = f"{plot}-worker"
    if mode == "directory":
        wt, args = world.sessions / name, [plot, name]
    else:
        repo = target(tmp_path / "repo")
        git(repo, "remote", "add", "origin", "https://example.invalid/fixture/scratch.git")
        wt, args = repo / ".worktrees" / name, [str(repo), plot, name]
    launch(world, *args, "--tool", tool)
    return Scene(world, wt, [*args, "--tool", tool])


def _install(world: Machine, *args: str) -> None:
    subprocess.run([str(CLI), "install", *args], env=world.env, check=True, capture_output=True)


@pytest.mark.parametrize("tool", ["claude", "codex"])
@pytest.mark.parametrize("mode", ["inject", "committed", "seed", "directory"])
def test_adoption_preserves_workspace(tmp_path, mode, tool):
    """Bug: redispatch replays preparation and rewrites files, staging, branch or session state."""
    scene = _prepared(tmp_path, mode, tool)
    (scene.wt / f"{scene.wt.name}-NOTES.md").write_text("saved handoff\n")
    (scene.wt / ".slot.env").write_text("keep allocation\n")
    if mode != "directory":
        (scene.wt / "work.txt").write_text("staged\n")
        git(scene.wt, "add", "work.txt")
        (scene.wt / "work.txt").write_text("staged\nunstaged\n")
    root = tmp_path / ("sessions" if mode == "directory" else "repo")
    before = snapshot(root)
    result = launch(scene.world, *scene.args, "--redispatch")
    assert "existing workspace adopted" in result.stdout
    assert snapshot(root) == before
    upstream = {str(root.resolve())} if mode == "committed" else set()
    vault = str(scene.world.vault.resolve())
    assert codex_writable(scene.wt) == {
        vault,
        *upstream,
        *temporary_roots(scene.wt),
    }
    assert "--add-dir" not in result.stdout
    if mode != "directory":
        git(scene.wt, "commit", "-qm", "application")
        assert git(scene.wt, "branch", "--show-current").strip() == scene.wt.name


def _take_main(scene: Scene, links: dict[str, str], files: dict[str, str] | None = None) -> None:
    """Main gains tracked configuration, and the task branch takes it, so Git writes it."""
    repo = scene.wt.parent.parent
    for relative, text in (files or {}).items():
        (repo / relative).parent.mkdir(parents=True, exist_ok=True)
        (repo / relative).write_text(text)
    for relative, destination in links.items():
        (repo / relative).parent.mkdir(parents=True, exist_ok=True)
        (repo / relative).symlink_to(destination)
    git(repo, "add", "-f", ".")
    git(repo, "commit", "-qm", "tracked configuration")
    git(scene.wt, "merge", "-q", "--no-edit", "main")


SHARED = {"shared/sow.md": "repository sow\n", "shared/only-repo.md": "repository only\n"}
LINKS = {
    ".agents/skills/sow/SKILL.md": "../../../shared/sow.md",
    ".agents/skills/only-repo/SKILL.md": "../../../shared/only-repo.md",
}


def test_redispatch_restores_tracked_links_git_wrote_after_launch(tmp_path):
    """Bug: redispatch refuses tracked in-repository links that the first launch accepted."""
    scene = _prepared(tmp_path, "inject")
    delivered = (scene.wt / ".agents/skills/sow/SKILL.md").read_bytes()
    _take_main(scene, LINKS, SHARED)
    assert (scene.wt / ".agents/skills/sow/SKILL.md").is_symlink()
    result = launch(scene.world, *scene.args, "--redispatch")
    assert "existing workspace adopted" in result.stdout
    sow = scene.wt / ".agents/skills/sow/SKILL.md"
    assert not sow.is_symlink() and sow.read_bytes() == delivered
    assert not (scene.wt / ".agents/skills/only-repo").exists()
    assert git(scene.wt, "status", "--porcelain") == ""
    assert (scene.wt / "shared/sow.md").read_text() == "repository sow\n"


def test_redispatch_restores_a_native_folder_git_wrote_as_a_link(tmp_path):
    """Bug: a tracked link at a native folder path refuses after Git writes it, although the first
    launch replaced it."""
    scene = _prepared(tmp_path, "inject")
    _take_main(scene, {".claude/agents": "../shared/sow.md"}, SHARED)
    assert (scene.wt / ".claude/agents").is_symlink()
    result = launch(scene.world, *scene.args, "--redispatch")
    assert "existing workspace adopted" in result.stdout
    agents = scene.wt / ".claude/agents"
    assert agents.is_dir() and not agents.is_symlink()
    assert git(scene.wt, "status", "--porcelain") == ""


def _main_with(links: dict[str, str], files: dict[str, str] | None = None, then=None):
    def damage(scene: Scene) -> dict[str, str]:
        _take_main(scene, links, files)
        if then:
            then(scene)
        return {}

    return damage


def _plant_link(scene: Scene) -> None:
    (scene.wt / ".agents/skills/planted").symlink_to("../../shared")


def _edit(scene: Scene) -> None:
    (scene.wt / ".agents/skills/only-repo/SKILL.md").write_text("edited by the session\n")


def _stage_link(scene: Scene) -> None:
    (scene.wt / ".agents/skills/mine").mkdir()
    (scene.wt / ".agents/skills/mine/SKILL.md").symlink_to("../../../shared/sow.md")
    git(scene.wt, "add", "-f", ".agents/skills/mine/SKILL.md")


def _drop_copies(scene: Scene) -> None:
    remove_tree(_state_dir(scene) / "delivered")


def _link_parent_outside(scene: Scene) -> None:
    """The tracked file still matches its blob, but through a parent that leaves the repository."""
    outside = scene.world.root / "outside"
    (scene.wt / ".agents/skills/only-repo").rename(outside)
    (scene.wt / ".agents/skills/only-repo").symlink_to(outside)


def _hold_index(scene: Scene) -> None:
    Path(git(scene.wt, "rev-parse", "--absolute-git-dir").strip(), "index.lock").touch()


ONLY_REPO = {".agents/skills/only-repo/SKILL.md": "repository only\n"}
TRACKED_REFUSALS = [
    (_main_with({".agents/skills/out/SKILL.md": "/etc/hostname"}), "points outside the repository"),
    (_main_with(LINKS, SHARED, _plant_link), "symlinked configuration path"),
    (
        _main_with({}, ONLY_REPO, _edit),
        '".agents/skills/only-repo/SKILL.md"; preserve this workspace',
    ),
    (_main_with({}, SHARED, _stage_link), "symlinked configuration path"),
    (_main_with({}, ONLY_REPO, _link_parent_outside), "symlinked configuration path"),
    (_main_with(LINKS, SHARED, _drop_copies), "no private copy of the delivered file"),
    (_main_with(LINKS, SHARED, _hold_index), "git update-index failed"),
]


@pytest.mark.parametrize(("damage", "message"), TRACKED_REFUSALS)
def test_untrusted_tracked_configuration_is_refused_unrepaired(tmp_path, damage, message):
    """Bug: the restore removes session work, follows a link out of the repository, or writes
    before a refusal."""
    scene = _prepared(tmp_path, "inject")
    damage(scene)
    before = snapshot(tmp_path)
    result = launch(scene.world, *scene.args, "--redispatch", ok=False)
    assert message in result.stderr
    assert snapshot(tmp_path) == before


def test_shipping_verification_alone_writes_nothing(tmp_path):
    """Bug: the verify-only route of the CI rerun helper repairs the workspace."""
    scene = _prepared(tmp_path, "inject")
    _take_main(scene, LINKS, SHARED)
    before = snapshot(tmp_path)
    helper = _state_dir(scene) / "config-install.py"
    result = subprocess.run(
        ["python3", str(helper), "--verify-shipping"],
        cwd=scene.wt, env=scene.world.env, capture_output=True, text=True, timeout=60,
    )  # fmt: skip
    assert result.returncode == 1 and "symlinked configuration path" in result.stderr
    assert snapshot(tmp_path) == before


def _refuse_closure(monkeypatch) -> list[str]:
    """A regression would reach the real closure, so it stops here instead of closing a worker."""
    closed = []

    def close(launch):
        closed.append(launch.name)
        raise Stop(99, "closure reached")

    monkeypatch.setattr(closure, "close", close)
    return closed


def test_old_grant_refuses_before_closure(tmp_path, monkeypatch, capfd):
    """Bug: a pre-vault grant closes the running worker before refusing its replacement."""
    world = machine(tmp_path)
    repo = target(tmp_path / "repo")
    old, fresh = repo / ".worktrees/slopmeister-old", repo / ".worktrees/slopmeister-fresh"
    git(repo, "worktree", "add", "-q", "--no-track", "-b", old.name, str(old))
    _install(world, "--prepare", "slopmeister", str(old), "--grant", str(repo))
    before = snapshot(old)
    closed = _refuse_closure(monkeypatch)
    live = {"PLOT_SESSION_NO_LAUNCH": "0"}
    args = str(repo), "slopmeister", old.name, "--redispatch"
    assert launch_here(monkeypatch, world, *args, **live) == 1
    stderr = capfd.readouterr().err
    assert "saved configuration identity or permission disagrees" in stderr
    assert "report the refusal to the operator" in stderr
    assert (closed, snapshot(old)) == ([], before)
    launch(world, str(repo), "slopmeister", fresh.name)
    grants = "--grant", str(repo), "--grant", str(world.vault)
    _install(world, "--check", "slopmeister", str(fresh), *grants)
    assert snapshot(old) == before


def _state_dir(scene: Scene) -> Path:
    gitdir = Path(git(scene.wt, "rev-parse", "--absolute-git-dir").strip())
    return gitdir / "slopmeister-config"


def test_failed_preflight_leaves_the_predecessor_running(tmp_path, monkeypatch, capfd):
    """Bug: redispatch closes the running worker before its write tools fail the preflight."""
    scene = _prepared(tmp_path, "committed")
    closed = _refuse_closure(monkeypatch)
    monkeypatch.setattr(native_check, "writers", lambda launch: ["jira_write"])

    def refuse(launch, names):
        raise native_check.Refused("jira_write failed")

    monkeypatch.setattr(native_check, "_start", refuse)
    requests = []
    real = launch_workspace.prepare
    monkeypatch.setattr(launch_workspace, "prepare", lambda r: requests.append(r) or real(r))
    live = {"PLOT_SESSION_NO_LAUNCH": "0"}
    assert launch_here(monkeypatch, scene.world, *scene.args, "--redispatch", **live) == 1
    stderr = capfd.readouterr().err
    assert "native write tools jira_write cannot start" in stderr
    assert "the earlier session keeps running" in stderr
    assert closed == []
    assert [request.refresh for request in requests] == [True]


@pytest.mark.parametrize("lose_branch", [False, True])
def test_stale_listing_rechecks_the_prepared_repository(tmp_path, monkeypatch, capfd, lose_branch):
    """The worktree can switch branches while the old terminal closes."""
    scene = _prepared(tmp_path, "committed", "codex")
    root = scene.wt
    notes = root / f"{root.name}-NOTES.md"
    notes.write_text("Resume this job.")
    handle = scene.world.root / "state" / f"{root.name}.orca"
    handle.write_text("old")
    delivered = []
    monkeypatch.setattr(cli, "_deliver_open", lambda launch: delivered.append(launch.wt))
    _stopped_process(root, monkeypatch)

    def close(*_, **kwargs):
        launch_identity.write(root, (root.name, "codex", str(uuid.uuid4())))
        if lose_branch:
            git(root, "switch", "-qc", "other")
        return True

    monkeypatch.setattr(closure.terminal, "close", close)
    code = launch_here(
        monkeypatch, scene.world, *scene.args, "--redispatch", PLOT_SESSION_NO_LAUNCH="0"
    )
    output = capfd.readouterr()
    if lose_branch:
        assert code == 1 and "no replacement started" in output.err
        assert handle.read_text() == "old" and not delivered
    else:
        assert code == 0 and "retrying redispatch" in output.out
        assert delivered == [root] and not handle.exists()
    assert notes.read_text() == "Resume this job."


def _stopped_process(root, monkeypatch):
    monkeypatch.setattr(native_check, "check", lambda launch: None)
    monkeypatch.setattr(closure.terminal, "ready", lambda: True)
    monkeypatch.setattr(closure.terminal, "terminals", lambda **_: {"old": str(root)})
    monkeypatch.setattr(closure, "POLL_ATTEMPTS", 0)
    old = [closure.Process(4000, "codex", "tty", "birth", str(root), True, False)]
    monkeypatch.setattr(closure, "census", lambda _: old.copy())
    monkeypatch.setattr(closure.inventory, "parents", dict)
    monkeypatch.setattr(closure, "_preflight_signals", lambda _: None)
    monkeypatch.setattr(closure, "_terminate", lambda *_: old.clear())
    monkeypatch.setattr(closure, "_signature", lambda *_: None)
