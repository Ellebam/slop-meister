"""A running session takes up the rules its source checkout's origin main carries, in place."""

from dataclasses import dataclass
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import threading
import time

import pytest

from slopmeister.install import check, payload
from slopmeister.install import reload as installer_reload
from slopmeister.install.models import InstallContext, InstallRequest
from slopmeister.install.roles import NIGHT_STANDING, PROOF
from slopmeister.removal import SCRATCH
from slopmeister.session.service_actions import runtime
from tests.integration.install.helpers import profile
from tests.integration.install.installer_helpers import checkout
from tests.integration.launch.helpers import (
    ROOT,
    Machine,
    declare,
    executable,
    launch,
    machine,
    snapshot,
    target,
)
from tests.support.proof_launch import ORCA_LIST
from tests.support.repos import git

PLOT = "example-client"
NAME = "example-client-reload"
RULE = "\nreloaded rule line\n"


@dataclass
class Scene:
    world: Machine
    source: Path
    root: Path
    wt: Path
    args: list[str]
    declared: str

    def run(self, *args: str, **options) -> subprocess.CompletedProcess[str]:
        cli = str(self.source / "bin/slopmeister")
        return launch(self.world, *args, cli=cli, PLOT_DECLARATIONS=self.declared, **options)

    def reload(self, ok: bool | None = True) -> subprocess.CompletedProcess[str]:
        return self.run(*self.args, "--reload", ok=ok, kickoff="")

    def agreements(self) -> list[str]:
        return [(self.wt / name).read_text() for name in ("CLAUDE.md", "AGENTS.md")]


def _source(tmp_path: Path) -> Path:
    """A Slopmeister checkout whose origin main is a scratch bare repository."""
    source = checkout(tmp_path / "source")
    shutil.copy2(ROOT / ".gitignore", source / ".gitignore")
    git(source, "init", "-q", "-b", "main")
    git(source, "add", "-A")
    git(source, "commit", "-qm", "source")
    origin = tmp_path / "origin.git"
    subprocess.run(["git", "init", "-q", "--bare", str(origin)], check=True)
    git(source, "remote", "add", "origin", str(origin))
    git(source, "push", "-q", "origin", "main")
    return source


def _merged(source: Path, text: str = RULE) -> None:
    """A rule change lands on origin main and in the source checkout."""
    for tool in ("claude", "codex"):
        with (source / f"dist/{tool}/plots/{PLOT}.md").open("a") as stream:
            stream.write(text)
    git(source, "commit", "-qam", "rule")
    git(source, "push", "-q", "origin", "main")


def _plot(scene: Scene, old: str, new: str) -> None:
    plot = Path(scene.declared) / PLOT / "plot.toml"
    plot.write_text(plot.read_text().replace(old, new))


def _scene(tmp_path: Path, shape: str = "worktree", *role: str, **env: str) -> Scene:
    world = machine(tmp_path)
    source = _source(tmp_path)
    declared = str(declare(tmp_path / "plots", PLOT, "inject"))
    target_lines = env.pop("target_lines", "")
    _plot(Scene(world, source, tmp_path, tmp_path, [], declared), "[target]\n",
          "[target]\n" + target_lines)  # fmt: skip
    if shape == "directory":
        root, wt, args = world.sessions, world.sessions / NAME, [PLOT, NAME, "--directory"]
    else:
        root = target(tmp_path / "repo")
        wt, args = root / ".worktrees" / NAME, [str(root), PLOT, NAME]
    scene = Scene(world, source, root, wt, args, declared)
    if "--proof-for" in role:
        world.state.mkdir(parents=True, exist_ok=True)
        (world.state / "owner-1.orca").write_text("term_owner\n")
        env["PLOT_SESSION_ORCA"] = str(executable(tmp_path / "orca", ORCA_LIST))
    scene.run(*args, *role, **env)
    return scene


def _check(scene: Scene) -> None:
    command = [str(scene.source / "bin/slopmeister"), "install", "--check", PLOT, str(scene.wt)]
    command += ["--grant", str(scene.world.vault)]
    result = subprocess.run(command, env=scene.world.env, capture_output=True, text=True)
    assert result.returncode == 0, result.stderr


def _task_state(scene: Scene) -> tuple[list, list]:
    """Everything a reload must keep: workspace, branch, index, notes, kickoff, Run and claim."""
    prefix = scene.wt.relative_to(scene.root).as_posix() + "/"
    rules = tuple(prefix + name for name in installer_reload.RELOAD_ROOTS)
    saved = ("state.json", "repositories.lock", "delivered", *installer_reload.STATE_FILES)

    def kept(path: str) -> bool:
        parts = path.split("/")
        state = [i for i, part in enumerate(parts) if part.endswith("slopmeister-config")]
        reloaded = bool(state) and parts[state[0] + 1 : state[0] + 2] in ([name] for name in saved)
        return not reloaded and not path.startswith(rules)

    return [row for row in snapshot(scene.root) if kept(row[0])], snapshot(scene.world.state)


@pytest.mark.parametrize("shape", ["worktree", "directory"])
def test_tracer_reload_delivers_merged_rule(tmp_path, shape):
    """Bug: a merged rule reaches only a fresh launch, the running session keeps old rules."""
    scene = _scene(tmp_path, shape)
    (scene.wt / f"{NAME}-NOTES.md").write_text("saved handoff\n")
    (check.state_directory(scene.wt)[0] / "issue.json").write_text('{"issue": 999}\n')
    if shape == "worktree":
        (scene.wt / "work.txt").write_text("staged\n")
        git(scene.wt, "add", "work.txt")
    before = _task_state(scene)
    assert not any(RULE in text for text in scene.agreements())
    _merged(scene.source)
    result = scene.reload()
    assert "plot-session: rules reloaded" in result.stdout
    assert all(RULE in text for text in scene.agreements())
    assert _task_state(scene) == before
    _check(scene)


@pytest.mark.parametrize("change", ["uncommitted", "unpushed", "ignored"])
def test_reload_refuses_rules_not_merged_to_main(tmp_path, change):
    """Bug: a reload delivers a branch, a working-tree edit or an ignored file under the rendered
    tree as if it were a merged rule."""
    scene = _scene(tmp_path)
    launched = scene.agreements()
    _merged(scene.source)
    if change == "ignored":
        extra = scene.source / "dist/claude/skills/ripe/tmp/extra.md"
        extra.parent.mkdir()
        extra.write_text("not merged\n")
    else:
        git(scene.source, "push", "-q", "origin", "HEAD~1:main", "--force")
    if change == "uncommitted":
        git(scene.source, "reset", "-q", "HEAD~1")
    result = scene.reload(ok=False)
    reason = "not at origin main" if change == "unpushed" else "uncommitted changes"
    assert reason in result.stderr
    assert scene.agreements() == launched
    _check(scene)


def test_reload_refuses_another_checkout_and_changed_authority(tmp_path):
    """Bug: a task branch's entry, a launch flag, a widened plot permission, a dropped unattended
    choice or a Night grant the launch withheld rewrites a session's rules."""
    scene = _scene(tmp_path, target_lines='unattended = true\nnight_mode = "off"\n')
    launched = scene.agreements()
    assert not any(NIGHT_STANDING in text for text in launched)
    _merged(scene.source)
    other = launch(scene.world, *scene.args, "--reload", ok=False, kickoff="",
                   PLOT_DECLARATIONS=scene.declared)  # fmt: skip
    assert f"reload this session with {scene.source}/bin/slopmeister" in other.stderr
    for flag in (("--tool", "codex"), ("--resume", "0b1c2d3e-0000-4000-8000-000000000000"),
                 ("--resume", "")):  # fmt: skip
        tool = scene.run(*scene.args, "--reload", *flag, ok=False, kickoff="")
        assert "--reload takes only the repository path, plot and name" in tool.stderr
    _plot(scene, 'commit = "allow"', 'commit = "allow"\nshipping = "allow"')
    assert "plot permissions changed since launch" in scene.reload(ok=False).stderr
    _plot(scene, 'commit = "allow"\nshipping = "allow"', 'commit = "allow"')
    _plot(scene, "unattended = true\n", "")
    assert "unattended choice changed since launch" in scene.reload(ok=False).stderr
    _plot(scene, "[target]\n", "[target]\nunattended = true\n")
    _plot(scene, 'night_mode = "off"\n', "")
    assert "Night mode grant changed since launch" in scene.reload(ok=False).stderr
    assert scene.agreements() == launched
    _plot(scene, "unattended = true\n", 'unattended = true\nnight_mode = "off"\n')
    _check(scene)


@pytest.mark.skipif(bool(runtime.missing()), reason="service actions need the host's op and Python")
def test_reload_refuses_a_changed_service_action_text(tmp_path):
    """Bug: the agreements name a service consumer revision the session never installed."""
    profiles = tmp_path / "home/.config/slopmeister/access" / PLOT
    profiles.mkdir(parents=True)
    (profiles / "jira-read.json").write_text(json.dumps(profile(PLOT)))
    (profiles / "jira-read.json").chmod(0o600)
    scene = _scene(tmp_path, target_lines='service_actions = ["jira-read"]\n')
    launched = scene.agreements()
    revision = scene.wt / ".codex/service-actions/jira-read/revision"
    installed = revision.read_text()
    assert all(f"revision {installed.strip()[:12]}" in text for text in launched)
    with (scene.source / "slopmeister/session/service_actions/entry.py").open("a") as stream:
        stream.write("\n# A newer service consumer.\n")
    _merged(scene.source)
    assert "service actions changed since launch" in scene.reload(ok=False).stderr
    assert scene.agreements() == launched
    assert revision.read_text() == installed


def test_reload_refuses_a_hand_edited_copy(tmp_path):
    """Bug: a reload overwrites a hand-edited fixed copy, so the edit no longer shows as drift."""
    scene = _scene(tmp_path)
    edited = scene.wt / ".claude/skills/ripe/SKILL.md"
    edited.write_text(edited.read_text() + "edited by hand\n")
    _merged(scene.source)
    result = scene.reload(ok=False)
    assert "saved session configuration has changed" in result.stderr
    assert "edited by hand" in edited.read_text()
    assert not any(RULE in text for text in scene.agreements())


def test_reload_keeps_a_proof_session_role(tmp_path):
    """Bug: a reloaded proof session loses its proof role and gains the standing Night grant."""
    scene = _scene(tmp_path, "worktree", "--proof-for", "owner-1")
    _merged(scene.source)
    scene.reload()
    proof = PROOF.format(name="owner-1")
    assert all(proof in text and NIGHT_STANDING not in text for text in scene.agreements())
    assert all(RULE in text for text in scene.agreements())


def test_reload_refuses_a_symlinked_staging_path(tmp_path):
    """Bug: a symlinked scratch folder makes the staging cleanup delete files outside the
    workspace."""
    scene = _scene(tmp_path)
    outside = tmp_path / "outside"
    (outside / "rules-reload").mkdir(parents=True)
    (outside / "rules-reload/keep.txt").write_text("keep\n")
    scratch = scene.wt / SCRATCH
    shutil.rmtree(scratch, ignore_errors=True)
    scratch.symlink_to(outside)
    _merged(scene.source)
    assert "symlinked configuration path" in scene.reload(ok=False).stderr
    assert (outside / "rules-reload/keep.txt").read_text() == "keep\n"
    assert not any(RULE in text for text in scene.agreements())


def test_reload_keeps_a_companion_added_while_it_builds(tmp_path, monkeypatch):
    """Bug: a repository add that lands while the reload builds is lost from the saved state."""
    scene = _scene(tmp_path)
    _merged(scene.source)
    for key, value in {**scene.world.env, "PLOT_DECLARATIONS": scene.declared}.items():
        monkeypatch.setenv(key, value)
    monkeypatch.setattr(payload, "ROOT", scene.source)
    companion = target(tmp_path / "companion")
    state = check.state_directory(scene.wt)[0] / "state.json"
    bake = installer_reload.session_snapshot.bake

    def added_meanwhile(*args, **kwargs):
        command = [str(scene.source / "bin/slopmeister"), "repository", "add"]
        command += ["--workspace", str(scene.wt), "--repo", str(companion)]
        subprocess.run(command, env=dict(os.environ), capture_output=True, timeout=60, check=True)
        return bake(*args, **kwargs)

    monkeypatch.setattr(installer_reload.session_snapshot, "bake", added_meanwhile)
    request = InstallRequest("--reload", PLOT, str(scene.wt), None, [str(scene.world.vault)])
    installer_reload.reload(request)
    assert len(json.loads(state.read_text())["repositories"]) == 2
    assert all(RULE in text for text in scene.agreements())


def test_reload_removes_a_retired_skill(tmp_path):
    """Bug: a skill removed on main stays in the running session and passes its check."""
    scene = _scene(tmp_path)
    manifest = scene.source / "dist/manifest.tsv"
    manifest.write_text(manifest.read_text().replace("skill\tdummy\tshared\n", ""))
    git(scene.source, "rm", "-rq", "dist/claude/skills/dummy", "dist/codex/skills/dummy")
    _merged(scene.source)
    scene.reload()
    assert not (scene.wt / ".claude/skills/dummy").exists()
    assert not (scene.wt / ".agents/skills/dummy").exists()
    _check(scene)


@pytest.mark.parametrize("failing", ["save", "check"])
def test_failed_swap_restores_the_verified_copies_and_retries(tmp_path, monkeypatch, failing):
    """Bug: an interrupted reload or a failed final check leaves a mixed copy that refuses every
    later reload or check."""
    scene = _scene(tmp_path)
    launched = scene.agreements()
    state_dir = check.state_directory(scene.wt)[0]
    request = InstallRequest("--reload", PLOT, str(scene.wt), None, [])
    context = InstallContext(request, scene.source, {}, scene.wt, False, "-", "deny", [])
    context.state, context.state_dir = {"source_identity": "fresh"}, state_dir

    def refused(*_args):
        raise OSError("state write refused")

    monkeypatch.setattr(installer_reload if failing == "save" else check, failing, refused)
    with pytest.raises(OSError, match="state write refused"):
        installer_reload._swap(context, {"CLAUDE.md": (b"partial\n", 0o644)})
    monkeypatch.undo()
    assert scene.agreements() == launched
    _check(scene)
    _merged(scene.source)
    scene.reload()
    assert all(RULE in text for text in scene.agreements())


def test_a_waiting_reload_leaves_the_staged_copies_of_a_running_one(tmp_path):
    """Bug: a second reload clears the shared staging folders before it takes the lock, so a
    failing first reload has no copies left to restore."""
    scene = _scene(tmp_path)
    state_dir = check.state_directory(scene.wt)[0]
    request = InstallRequest("--reload", PLOT, str(scene.wt), None, [])
    context = InstallContext(request, scene.source, {}, scene.wt, False, "-", "deny", [])
    context.state, context.state_dir = {"source_identity": "fresh"}, state_dir
    kept = scene.wt / SCRATCH / "rules-reload/CLAUDE.md"
    kept.parent.mkdir(parents=True)
    kept.write_text("launch copy\n")
    launched, failed = scene.agreements(), []

    def swap():
        # The made-up identity fails the final check, so the waiting reload restores and stops.
        with pytest.raises(ValueError, match="identity"):
            installer_reload._swap(context, {})
        failed.append(True)

    with (state_dir / "repositories.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        waiting = threading.Thread(target=swap)
        waiting.start()
        time.sleep(0.5)
        assert kept.read_text() == "launch copy\n"
    waiting.join(timeout=60)
    assert failed and scene.agreements() == launched
    _check(scene)
