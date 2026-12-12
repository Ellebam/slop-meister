"""agy launches plots with service actions and >24,000 B agreements via .agents/AGENTS.md."""

import json
from pathlib import Path

import pytest

from slopmeister.agy import launch as agy
from slopmeister.install import check
from slopmeister.install import reload as installer_reload
from slopmeister.install.models import InstallContext, InstallRequest
from slopmeister.install.prepare import (
    AGY_FILE_LIMIT,
)
from slopmeister.launch.model import Launch
from slopmeister.session import launch_identity
from tests.integration.launch.helpers import ROOT, launch_in_process
from tests.integration.launch.test_agy import PLOT, started_from, world_with_agy
from tests.integration.launch.test_reload import PLOT as RELOAD_PLOT
from tests.integration.launch.test_reload import _check, _merged, _scene
from tests.support.repos import git


def _asc_profile(home: Path, plot: str = "example-client") -> None:
    profile_dir = home / ".config/slopmeister/access" / plot
    profile_dir.mkdir(parents=True, exist_ok=True)
    path = profile_dir / "asc-read.json"
    path.write_text(
        json.dumps(
            {
                "action": "asc-read",
                "plot": plot,
                "account_id": "A" * 26,
                "vault_id": "B" * 26,
                "vault_name": "Automation",
                "token_file": "/tmp/token.env",
                "key_ref": "op://Automation/ASC/notesPlain",
                "key_id_ref": "op://Automation/ASC/key_id",
                "issuer_ref": "op://Automation/ASC/issuer_id",
                "app_id": "1234567890",
            }
        )
    )
    path.chmod(0o600)


def test_service_action_plot_launches_when_agreement_fits_and_matches_estimate(
    tmp_path, monkeypatch
):
    """Bug: agy refused every service-action plot instead of checking the full rendered size."""
    monkeypatch.setattr("slopmeister.install.prepare.admit", lambda: None)
    world, repo = world_with_agy(
        tmp_path,
        PLOT.replace('tasks = "manual"', 'tasks = "manual"\nservice_actions = ["asc-read"]'),
    )
    _asc_profile(tmp_path / "home")
    result = launch_in_process(
        world, str(repo), "example-client", "example-client-agy", "--tool", "agy"
    )
    worktree = repo / ".worktrees/example-client-agy"
    installed = (worktree / "AGENTS.md").read_bytes()
    assert len(installed) <= AGY_FILE_LIMIT and not (worktree / ".agents/AGENTS.md").exists()
    expected_doc = (ROOT / "src/service-actions/instructions.md").read_bytes()
    for native in (".codex", ".claude"):
        delivered = worktree / native / "service-actions/instructions.md"
        assert delivered.read_bytes() == expected_doc and delivered.stat().st_mode & 0o777 == 0o444
    recorded = started_from(world, tmp_path, result)
    denies = set(json.loads(recorded["argv"][1])["permissions"]["deny"])
    assert f"write_file({worktree / '.codex/service-actions'})" in denies
    assert f"write_file({worktree / '.claude/service-actions'})" in denies
    for name in ("PLOT_DECLARATIONS", "HOME"):
        monkeypatch.setenv(name, world.env[name])
    probe = Launch("example-client", "example-client-agy", str(repo), tool="agy", repo=repo)
    assert agy._agreement_size(probe) == len(installed)


def test_over_limit_agreement_refuses_before_preparation(tmp_path, monkeypatch):
    """Agreements above the limit refuse before preparation, naming plot, size and limit."""
    world, repo = world_with_agy(
        tmp_path,
        PLOT.replace('tasks = "manual"', 'tasks = "manual"\nservice_actions = ["asc-read"]'),
    )
    dist_copy = tmp_path / "dist"
    (dist_copy / "codex/plots").mkdir(parents=True)
    original = (ROOT / "dist/codex/plots/example-client.md").read_bytes()
    huge = original + b"\n" + (b"Rule line for huge plot.\n" * 1100)
    (dist_copy / "codex/plots/example-client.md").write_bytes(huge)
    monkeypatch.setattr(agy, "DIST", dist_copy)
    refused = launch_in_process(
        world, str(repo), "example-client", "example-client-huge", "--tool", "agy", ok=False
    )
    for name in ("PLOT_DECLARATIONS", "HOME"):
        monkeypatch.setenv(name, world.env[name])
    expected = agy._agreement_size(
        Launch("example-client", "example-client-huge", str(repo), tool="agy", repo=repo)
    )
    assert f"plot 'example-client' gives a {expected}-byte agreement" in refused.stderr
    assert f"{agy.RULES_TOTAL_LIMIT} bytes" in refused.stderr
    assert not (repo / ".worktrees").exists()


def test_reload_rolls_back_newly_added_agy_continuation_on_failure(tmp_path, monkeypatch):
    """Bug: a failed reload swap leaves behind a newly created .agents/AGENTS.md after rollback."""
    scene = _scene(tmp_path)
    continuation = scene.wt / ".agents/AGENTS.md"
    assert not continuation.exists()
    state_dir = check.state_directory(scene.wt)[0]
    original_state = (state_dir / "state.json").read_bytes()
    request = InstallRequest("--reload", RELOAD_PLOT, str(scene.wt), None, [])
    context = InstallContext(request, scene.source, {}, scene.wt, False, "-", "deny", [])
    context.state, context.state_dir = {"source_identity": "fresh"}, state_dir
    monkeypatch.setattr(check, "check", lambda *_a: (_ for _ in ()).throw(OSError("check failed")))
    files = {
        "CLAUDE.md": (b"c\n", 0o644),
        ".agents/AGENTS.md": (b"# Agreement (continued)\nx\n", 0o644),
    }
    with pytest.raises(OSError, match="check failed"):
        installer_reload._swap(context, files)
    monkeypatch.undo()
    assert not continuation.exists()
    assert (state_dir / "state.json").read_bytes() == original_state
    _check(scene)


def test_reload_adds_and_removes_agy_continuation_across_24kb_boundary(tmp_path):
    """Crossing 24,000 B on reload creates .agents/AGENTS.md; shrinking removes it cleanly."""
    scene = _scene(tmp_path)
    continuation = scene.wt / ".agents/AGENTS.md"
    long_rule = "\n" + ("Reload growth rule line.\n" * 600) + "RELOAD_TAIL_OK\n"
    _merged(scene.source, long_rule)
    scene.reload()
    assert continuation.is_file() and "RELOAD_TAIL_OK" in continuation.read_text()
    _check(scene)
    for tool in ("claude", "codex"):
        path = scene.source / f"dist/{tool}/plots/{RELOAD_PLOT}.md"
        path.write_text(path.read_text().removesuffix(long_rule))
    git(scene.source, "commit", "-qam", "shrink")
    git(scene.source, "push", "-q", "origin", "main")
    scene.reload()
    assert not continuation.exists()
    _check(scene)


def test_reload_refuses_oversized_agreement_for_saved_agy_worker(tmp_path, monkeypatch):
    """Bug: --reload grew an agy worker's agreement past the byte limit, pushing security rules past
    agy's 24,000 B per-file read limit."""
    scene = _scene(tmp_path)
    monkeypatch.setenv("HOME", scene.world.env["HOME"])
    launch_identity.write(scene.wt, (scene.wt.name, "agy", "11111111-1111-1111-1111-111111111111"))
    before = scene.agreements()
    huge_rule = "\n" + ("Oversized reload rule line.\n" * 1100)
    _merged(scene.source, huge_rule)
    refused = scene.reload(ok=False)
    assert f"{agy.RULES_TOTAL_LIMIT} bytes" in refused.stderr
    assert scene.agreements() == before
    assert not (scene.wt / ".agents/AGENTS.md").exists()
    _check(scene)


def test_reload_early_staging_failure_preserves_existing_continuation(tmp_path, monkeypatch):
    """Bug: when an early staging rename failed before moving a pre-existing .agents/AGENTS.md,
    rollback deleted the original continuation and broke install --check."""
    scene = _scene(tmp_path)
    long_rule = "\n" + ("Reload growth rule line.\n" * 600) + "RELOAD_TAIL_OK\n"
    _merged(scene.source, long_rule)
    scene.reload()
    continuation = scene.wt / ".agents/AGENTS.md"
    original_cont = continuation.read_bytes()
    state_dir = check.state_directory(scene.wt)[0]
    original_state = (state_dir / "state.json").read_bytes()
    request = InstallRequest("--reload", RELOAD_PLOT, str(scene.wt), None, [])
    context = InstallContext(request, scene.source, {}, scene.wt, False, "-", "deny", [])
    context.state, context.state_dir = {"source_identity": "fresh"}, state_dir
    monkeypatch.setattr(
        installer_reload,
        "_stage_moves",
        lambda *_a: (_ for _ in ()).throw(OSError("early rename failed")),
    )
    with pytest.raises(OSError, match="early rename failed"):
        installer_reload._swap(context, {})
    monkeypatch.undo()
    assert continuation.read_bytes() == original_cont
    assert (state_dir / "state.json").read_bytes() == original_state
    _check(scene)
