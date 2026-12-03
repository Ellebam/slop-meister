from dataclasses import dataclass
from pathlib import Path

from tests.integration.install.installer_helpers import environment, install, project, worktree
from tests.support.repos import git


@dataclass(frozen=True)
class Pushed:
    workspace: Path
    origin: Path
    env: dict[str, str]


def remote_head(origin: Path, ref: str) -> str:
    return git(origin, "for-each-ref", "--format=%(objectname)", ref).strip()


def pushed(tmp_path: Path, branch: str = "shop-t", unattended: bool = False) -> Pushed:
    """A suffixed worktree shop-t-2 whose recorded push branch is shop-t, one commit ahead."""
    env = environment(tmp_path)
    if unattended:
        plot = tmp_path / "plots/example-app/plot.toml"
        plot.write_text(plot.read_text().replace("[target]\n", "[target]\nunattended = true\n", 1))
    origin = tmp_path / "origin.git"
    origin.mkdir()
    git(origin, "init", "-q", "--bare", "-b", "main")
    repo = project(tmp_path / "project")
    git(repo, "remote", "add", "origin", str(origin))
    git(repo, "push", "-q", "origin", "main", "main:shop-t")
    workspace = worktree(repo, "shop-t-2")
    install(env, "--prepare", "example-app", str(workspace), "--push-branch", branch)
    (workspace / "app.txt").write_text("changed\n")
    git(workspace, "commit", "-qam", "Change app")
    return Pushed(workspace, origin, env)
