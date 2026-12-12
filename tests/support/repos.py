"""Disposable Git repositories with a fixed identity, so tests never touch the operator's config."""

import atexit
from pathlib import Path
import shutil
import subprocess
import tempfile

GIT_ENV = {
    "GIT_AUTHOR_NAME": "test",
    "GIT_AUTHOR_EMAIL": "test@example.invalid",
    "GIT_COMMITTER_NAME": "test",
    "GIT_COMMITTER_EMAIL": "test@example.invalid",
    "GIT_CONFIG_GLOBAL": "/dev/null",
    "GIT_CONFIG_NOSYSTEM": "1",
}

_CACHE_ROOT: Path | None = None
_SCRATCH_TEMPLATES: dict[str, Path] = {}
_EMPTY_TEMPLATES: dict[str, Path] = {}


def _cache_dir() -> Path:
    global _CACHE_ROOT
    if _CACHE_ROOT is None:
        _CACHE_ROOT = Path(tempfile.mkdtemp(prefix="slopmeister-repo-cache-"))
        atexit.register(shutil.rmtree, _CACHE_ROOT, ignore_errors=True)
    return _CACHE_ROOT


def git(repo: Path, *args: str) -> str:
    import os

    env = {**os.environ, **GIT_ENV}
    # A background maintenance lock can disappear while copytree copies a template.
    command = ["git", "-c", "maintenance.auto=false", "-C", str(repo), *args]
    result = subprocess.run(command, capture_output=True, text=True, env=env, check=True)
    return result.stdout


def scratch_repo(path: Path, *, branch: str = "main") -> Path:
    """An initialised repository with one commit on `branch`."""
    template = _SCRATCH_TEMPLATES.get(branch)
    if template is None:
        template = _cache_dir() / f"scratch-{len(_SCRATCH_TEMPLATES)}"
        template.mkdir(parents=True, exist_ok=True)
        git(template, "init", "-q", "-b", branch)
        (template / "README.md").write_text("scratch\n")
        git(template, "add", "README.md")
        git(template, "commit", "-q", "-m", "Initial")
        _SCRATCH_TEMPLATES[branch] = template
    shutil.copytree(template, path, dirs_exist_ok=True)
    return path


def empty_repo(path: Path, *, branch: str = "main") -> Path:
    """An initialised repository with one empty commit on `branch`."""
    template = _EMPTY_TEMPLATES.get(branch)
    if template is None:
        template = _cache_dir() / f"empty-{len(_EMPTY_TEMPLATES)}"
        template.mkdir(parents=True, exist_ok=True)
        git(template, "init", "-q", "-b", branch)
        git(template, "commit", "-q", "--allow-empty", "-m", "init")
        _EMPTY_TEMPLATES[branch] = template
    shutil.copytree(template, path, dirs_exist_ok=True)
    return path
