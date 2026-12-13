"""A scratch machine and scratch targets for driving slopmeister plot-session."""

from __future__ import annotations

import atexit
from collections.abc import Callable
import contextlib
from dataclasses import dataclass, field
import hashlib
import io
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import tomllib
from unittest.mock import patch

from slopmeister import cli as root_cli
from slopmeister.launch import cli
from slopmeister.launch import issue as launch_issue
from slopmeister.launch.model import Launch
from slopmeister.removal import remove_tree
from tests.support.in_process import exit_code
from tests.support.repos import GIT_ENV, empty_repo

ROOT = Path(__file__).resolve().parents[3]
CLI = ROOT / "bin/slopmeister"
KICKOFF = "test kickoff"
CLAUDE_STUB = '#!/bin/sh\n[ "$1" = agents ] && echo "[]"\nexit 0\n'
# An empty process table, so a live worker named like a fixture session never refuses a launch.
PGREP_STUB = "#!/bin/sh\nexit 1\n"


@dataclass(frozen=True)
class Machine:
    root: Path
    env: dict[str, str] = field(repr=False)

    @property
    def state(self) -> Path:
        return Path(self.env["PLOT_SESSION_STATE_DIR"])

    @property
    def sessions(self) -> Path:
        return Path(self.env["PLOT_SESSION_ROOT"])

    @property
    def vault(self) -> Path:
        return Path(self.env["SLOPMEISTER_VAULT"])

    @property
    def claude(self) -> Path:
        return Path(self.env["CLAUDE_CONFIG_DIR"])

    @property
    def codex(self) -> Path:
        return Path(self.env["CODEX_HOME"])


def executable(path: Path, text: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(0o755)
    return path


_PLOTS_CACHE: Path | None = None


def ordinary_plots(path: Path) -> Path:
    """The committed declarations without workstation service actions."""
    global _PLOTS_CACHE
    if _PLOTS_CACHE is None:
        cache = Path(tempfile.mkdtemp(prefix="slopmeister-plots-cache-"))
        atexit.register(shutil.rmtree, cache, ignore_errors=True)
        for source in (ROOT / "plots").glob("*/plot.toml"):
            lines = source.read_text().splitlines(keepends=True)
            kept = "".join(line for line in lines if not line.startswith("service_actions ="))
            destination = cache / source.parent.name / "plot.toml"
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_text(kept)
        _PLOTS_CACHE = cache
    shutil.copytree(_PLOTS_CACHE, path, dirs_exist_ok=True)
    return path


def _machine_env(tmp_path: Path, plots: Path) -> dict[str, str]:
    home = tmp_path / "home"
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    env.pop("PLOT_SESSION_WORKTREE_FILE", None)
    env.pop("ORCA_TERMINAL_HANDLE", None)
    env.update(GIT_ENV)
    env.update(
        HOME=str(home),
        PATH=f"{tmp_path / 'bin'}:{os.environ['PATH']}",
        GIT_CONFIG_GLOBAL=str(tmp_path / "gitconfig"),
        GIT_CEILING_DIRECTORIES=str(tmp_path.parent),
        CLAUDE_CONFIG_DIR=str(tmp_path / "claude"),
        CODEX_HOME=str(tmp_path / "codex"),
        XDG_STATE_HOME=str(tmp_path / "xdg"),
        PLOT_SESSION_STATE_DIR=str(tmp_path / "state"),
        PLOT_SESSION_ROOT=str(tmp_path / "sessions"),
        SLOPMEISTER_VAULT=str(tmp_path / "vault"),
        PLOT_SESSION_NO_LAUNCH="1",
        PLOT_DECLARATIONS=str(plots),
    )
    return env


def machine_from(tmp_path: Path, plots: Path | None = None) -> Machine:
    """Reconstruct a fresh Machine wrapper for a restored scratch directory."""
    return Machine(tmp_path, _machine_env(tmp_path, plots or (tmp_path / "plots")))


def machine(tmp_path: Path) -> Machine:
    """Every store and state path a launch writes lives under tmp_path, never the operator's."""
    home = tmp_path / "home"
    executable(home / ".local/bin/codex", "#!/bin/sh\nexit 0\n")
    executable(tmp_path / "bin/claude", CLAUDE_STUB)
    executable(tmp_path / "bin/pgrep", PGREP_STUB)
    (tmp_path / "vault").mkdir()
    (tmp_path / "claude").mkdir()
    (tmp_path / "codex").mkdir()
    plots = ordinary_plots(tmp_path / "plots")
    return Machine(tmp_path, _machine_env(tmp_path, plots))


def temporary_roots(workspace: Path) -> set[str]:
    return {str(workspace / ".slopmeister-tmp")}


def codex_writable(workspace: Path) -> set[str]:
    """Codex 0.156 accepts no roots from a remote client, this project config is the grant."""
    config = tomllib.loads((workspace / ".codex/config.toml").read_text())
    return set(config["sandbox_workspace_write"]["writable_roots"])


def target(path: Path) -> Path:
    """A repository with one empty commit, the smallest thing a worktree can branch from."""
    return empty_repo(path)


def declare(root: Path, name: str, delivery: str, **values: str) -> Path:
    """A complete declaration: delivery is inject, seed, committed or - for no repository."""
    base = {"inject": "inject", "-": "freeform"}.get(delivery, "code")
    seed = "seed = true\n" if delivery == "seed" else ""
    text = f'[plot]\nbase = "{base}"\n{seed}\n[target]\ntasks = "{values.get("tasks", "manual")}"\n'
    if values.get("unattended") == "true":
        text += "unattended = true\n"
    if delivery != "-":
        permission = values.get("commit", "allow")
        text += f'\n[target.repository]\ncommit = "{permission}"\n\n[slots]\nnone = true\n'
    if "acceptance" in values:
        text += f'\n[hypergrowth]\nacceptance = "{values["acceptance"]}"\n'
    path = root / name / "plot.toml"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    return root


def launch(
    world: Machine, *args: str, kickoff: str = KICKOFF, ok: bool | None = True, **env: str
) -> subprocess.CompletedProcess[str]:
    """Run the command; ok=None accepts either outcome for tests that assert the code."""
    command = [env.pop("cli", str(CLI)), "plot-session", *args]
    result = subprocess.run(
        command,
        input=kickoff or "",
        env={**world.env, **env},
        capture_output=True,
        text=True,
        timeout=60,
    )
    if ok is not None:
        assert (result.returncode == 0) is ok, result.stdout + result.stderr
    return result


def launch_here(monkeypatch, world: Machine, *args: str, kickoff: str = KICKOFF, **env: str) -> int:
    """Run the launcher in this process, so a test can replace its sleep or its closure."""
    environment = {**world.env, **env}
    for key in set(os.environ) - set(environment):
        monkeypatch.delenv(key)
    for key, value in environment.items():
        monkeypatch.setenv(key, value)
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(kickoff.encode())))
    return cli.main(list(args))


@contextlib.contextmanager
def _isolated_cli_env(environment: dict[str, str], input_text: str):
    old_env, old_stdin, old_claim = dict(os.environ), sys.stdin, launch_issue.claim
    lock_fds: list[int] = []

    def tracked_claim(launch: Launch) -> None:
        try:
            old_claim(launch)
        finally:
            if launch.lock_fd is not None:
                lock_fds.append(launch.lock_fd)

    try:
        os.environ.clear()
        os.environ.update(environment)
        sys.stdin = io.TextIOWrapper(io.BytesIO(input_text.encode()))
        with patch.object(launch_issue, "claim", tracked_claim):
            yield
    finally:
        sys.stdin = old_stdin
        os.environ.clear()
        os.environ.update(old_env)
        for fd in lock_fds:
            with contextlib.suppress(OSError):
                os.close(fd)


def _run_in_process(
    world: Machine,
    argv: list[str],
    *,
    input_text: str = "",
    ok: bool | None = None,
    **env: str,
) -> subprocess.CompletedProcess[str]:
    """Run slopmeister.cli.main in-process with isolated environment, stdin and lock FDs."""
    out_buf, err_buf = io.StringIO(), io.StringIO()
    with (
        _isolated_cli_env({**world.env, **env}, input_text),
        contextlib.redirect_stdout(out_buf),
        contextlib.redirect_stderr(err_buf),
    ):
        try:
            code = root_cli.main(argv)
        except SystemExit as exc:
            code = exit_code(exc, err_buf)
    result = subprocess.CompletedProcess(
        argv, 0 if code is None else int(code), out_buf.getvalue(), err_buf.getvalue()
    )
    if ok is not None:
        assert (result.returncode == 0) is ok, result.stdout + result.stderr
    return result


def launch_in_process(
    world: Machine, *args: str, kickoff: str = KICKOFF, ok: bool | None = True, **env: str
) -> subprocess.CompletedProcess[str]:
    """Run plot-session in-process with the same interface as launch()."""
    if "cli" in env:
        return launch(world, *args, kickoff=kickoff, ok=ok, **env)
    return _run_in_process(world, ["plot-session", *args], input_text=kickoff or "", ok=ok, **env)


def cli_in_process(
    world: Machine, *args: str, input_text: str = "", ok: bool | None = None, **env: str
) -> subprocess.CompletedProcess[str]:
    """Run any slopmeister subcommand in-process with the same result shape as subprocess.run."""
    return _run_in_process(world, list(args), input_text=input_text, ok=ok, **env)


class ExactPathCache:
    """Build a fixture tree once at a fixed worker-private path, then restore it cleanly."""

    def __init__(self, prefix: str):
        self._prefix = prefix
        self._root: Path | None = None
        self._built: set[str] = set()

    def _base(self) -> Path:
        if self._root is None:
            self._root = Path(tempfile.mkdtemp(prefix=self._prefix))
            atexit.register(remove_tree, self._root)
        return self._root

    def restore(self, key: str, build: Callable[[Path], None]) -> Path:
        pair = self._base() / key
        work = pair / "work"
        backup = pair / "bak"
        if key not in self._built:
            work.mkdir(parents=True, exist_ok=True)
            build(work)
            shutil.copytree(work, backup, symlinks=True)
            self._built.add(key)
        else:
            if work.exists():
                remove_tree(work)
            shutil.copytree(backup, work, symlinks=True)
        return work


def reported(output: str, label: str) -> str:
    """A value from the launcher's indented report, such as `kickoff file`."""
    prefix = f"  {label}: "
    return next(line[len(prefix) :] for line in output.splitlines() if line.startswith(prefix))


def snapshot(root: Path) -> list[tuple[str, int, str]]:
    """Every path under root with its mode and content digest or link target.

    Git's own lock files come and go under background maintenance, so they are
    neither compared nor allowed to fail the walk when they vanish mid-read.
    """
    rows = (_row(path, root) for path in sorted(root.rglob("*")) if path.suffix != ".lock")
    return [row for row in rows if row is not None]


def _row(path: Path, root: Path) -> tuple[str, int, str] | None:
    try:
        mode = path.lstat().st_mode
        if path.is_symlink():
            value = os.readlink(path)
        elif path.is_file():
            value = hashlib.sha256(path.read_bytes()).hexdigest()
        else:
            value = ""
    except FileNotFoundError:
        return None
    return (str(path.relative_to(root)), stat.S_IMODE(mode), value)


def live_tool(tmp_path: Path, cwd: Path, kind: str) -> subprocess.Popen:
    """A real process named after its tool in cwd, which the census counts as its occupant."""
    sleeper = tmp_path / "live" / kind
    if not sleeper.exists():
        sleeper.parent.mkdir(exist_ok=True)
        # macOS checks copied binary signatures, Linux multi-call sleep rejects another name,
        # and a shell script forks a child carrying the tool name before sleep execs.
        binary = "/bin/sleep" if sys.platform == "darwin" else os.path.realpath(sys.executable)
        sleeper.symlink_to(binary)
    args = ["60"] if sys.platform == "darwin" else ["-I", "-S", "-c", "import time; time.sleep(60)"]
    return subprocess.Popen([str(sleeper), *args], cwd=cwd, start_new_session=True)
