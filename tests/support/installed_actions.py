import atexit
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import os
from pathlib import Path
import shutil
import tempfile
from types import SimpleNamespace
from unittest.mock import patch

from tests.integration.install.helpers import profile
from tests.support.repos import git, scratch_repo

CODEX = Path.home() / ".local/bin/codex"
SAFE_ENV = ("PATH", "USER", "LOGNAME", "SHELL", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR")

_WORKTREE_TEMPLATE: Path | None = None


def _worktree_template() -> Path:
    global _WORKTREE_TEMPLATE
    if _WORKTREE_TEMPLATE is not None:
        return _WORKTREE_TEMPLATE
    base = Path(tempfile.mkdtemp(prefix="slopmeister-actions-wt-"))
    atexit.register(shutil.rmtree, base, True)
    repo = scratch_repo(base / "repo")
    workspace = repo / ".worktrees/subject"
    git(repo, "worktree", "add", "-q", "-b", "subject", str(workspace))
    _WORKTREE_TEMPLATE = base
    return base


def _fixture(tmp_path, shape, selected="jira-read", unattended=False):
    home = tmp_path / "home"
    private = home / ".config/slopmeister/access/example-app"
    private.mkdir(parents=True)
    actions = [selected] if isinstance(selected, str) else selected
    for action in {value.replace("-write", "-read") for value in actions}:
        config = private / (action + ".json")
        config.write_text(json.dumps(profile("example-app") | {"action": action}))
        config.chmod(0o600)
    declarations = tmp_path / "plots/example-app"
    declarations.mkdir(parents=True)
    declaration = (
        '[plot]\nbase="code"\n[target]\ntasks="manual"\n'
        + ("unattended=true\n" if unattended else "")
        + f'service_actions={json.dumps(actions)}\n[target.repository]\ncommit="allow"\n'
        "[slots]\nnone=true\n"
    )
    (declarations / "plot.toml").write_text(declaration)
    env = {key: os.environ[key] for key in SAFE_ENV if key in os.environ} | {
        "HOME": str(home),
        "PLOT_DECLARATIONS": str(declarations.parent),
        "XDG_STATE_HOME": str(tmp_path / "state"),
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_CONFIG_NOSYSTEM": "1",
    }
    if shape == "directory":
        return tmp_path / "workspace", "--directory", env
    repo = tmp_path / "repo"
    shutil.copytree(_worktree_template() / "repo", repo)
    workspace = repo / ".worktrees/subject"
    gitdir = repo / ".git/worktrees/subject"
    (gitdir / "gitdir").write_text(f"{workspace / '.git'}\n")
    (workspace / ".git").write_text(f"gitdir: {gitdir}\n")
    return workspace, "--prepare", env


def _command(env, *args, ok=True, admission_error=None):
    from slopmeister.cli import main

    codex = Path(env["HOME"]) / ".local/bin/codex"
    if not codex.is_symlink():
        codex.parent.mkdir(parents=True, exist_ok=True)
        codex.symlink_to(CODEX)
    stdout, stderr = io.StringIO(), io.StringIO()
    with (
        patch.dict(os.environ, env, clear=True),
        patch("slopmeister.install.prepare.admit", side_effect=admission_error),
        redirect_stdout(stdout),
        redirect_stderr(stderr),
    ):
        code = main(["install", *args])
    result = SimpleNamespace(returncode=code, stdout=stdout.getvalue(), stderr=stderr.getvalue())
    assert (result.returncode == 0) == ok, result.stderr + result.stdout
    return result
