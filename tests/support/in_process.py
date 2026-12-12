"""Run Slopmeister CLI entry points in-process with isolated environment, cwd and stdio."""

from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from contextlib import ExitStack, contextmanager
import io
import os
from pathlib import Path
import subprocess
import sys

from slopmeister.cli import main as cli_main
from slopmeister.session import browser_runtime, browser_state


@contextmanager
def _swap_home_bindings(env: Mapping[str, str] | None):
    if env is None or "HOME" not in env:
        yield
        return
    home = Path(env["HOME"])
    saved_runtime = (
        browser_runtime.DATA_HOME,
        browser_runtime.PAGE_ENTRY,
        browser_runtime.LIBRARY,
        browser_runtime.DAEMON,
    )
    saved_state = (browser_state.PROFILES, browser_state.OPERATOR_PROFILE)
    page_tool = home / ".local/share/slopmeister/playwright"
    library = page_tool / "node_modules/playwright-core"
    browser_runtime.DATA_HOME = page_tool.parent
    browser_runtime.PAGE_ENTRY = page_tool / "node_modules/@playwright/cli/playwright-cli.js"
    browser_runtime.LIBRARY = library
    browser_runtime.DAEMON = library / "lib/entry/cliDaemon.js"
    browser_state.PROFILES = home / ".local/state/slopmeister/browsers"
    browser_state.OPERATOR_PROFILE = {
        "linux": home / ".config/google-chrome/Default",
        "darwin": home / "Library/Application Support/Google/Chrome/Default",
    }
    try:
        yield
    finally:
        (
            browser_runtime.DATA_HOME,
            browser_runtime.PAGE_ENTRY,
            browser_runtime.LIBRARY,
            browser_runtime.DAEMON,
        ) = saved_runtime
        browser_state.PROFILES, browser_state.OPERATOR_PROFILE = saved_state


@contextmanager
def _swap_env(env: Mapping[str, str] | None):
    if env is None:
        yield
        return
    saved = os.environ.copy()
    os.environ.clear()
    os.environ.update(env)
    try:
        yield
    finally:
        os.environ.clear()
        os.environ.update(saved)


@contextmanager
def _swap_cwd(cwd: Path | str | None):
    if cwd is None:
        yield
        return
    saved = os.getcwd()
    os.chdir(cwd)
    try:
        yield
    finally:
        os.chdir(saved)


@contextmanager
def _swap_argv(argv: list[str] | None):
    if argv is None:
        yield
        return
    saved = list(sys.argv)
    sys.argv[:] = argv
    try:
        yield
    finally:
        sys.argv[:] = saved


@contextmanager
def _swap_stdio(input_data: str | bytes | None):
    saved = (sys.stdin, sys.stdout, sys.stderr)
    out, err = io.StringIO(), io.StringIO()
    sys.stdout, sys.stderr = out, err
    if input_data is not None:
        raw = input_data.encode() if isinstance(input_data, str) else input_data
        sys.stdin = io.TextIOWrapper(io.BytesIO(raw))
    try:
        yield out, err
    finally:
        sys.stdin, sys.stdout, sys.stderr = saved


def exit_code(exit_error: SystemExit, err: io.StringIO) -> int:
    if exit_error.code is None:
        return 0
    if isinstance(exit_error.code, int):
        return exit_error.code
    err.write(f"{exit_error.code}\n")
    return 1


def _invoke(
    entry: Callable[[Sequence[str]], int],
    args: list[str],
    stack_args: tuple[Mapping[str, str] | None, Path | str | None, str | bytes | None],
    full_argv: list[str] | None,
) -> subprocess.CompletedProcess[str]:
    env, cwd, input_text = stack_args
    with ExitStack() as stack:
        stack.enter_context(_swap_env(env))
        stack.enter_context(_swap_home_bindings(env))
        stack.enter_context(_swap_cwd(cwd))
        stack.enter_context(_swap_argv(full_argv))
        out, err = stack.enter_context(_swap_stdio(input_text))
        try:
            code = entry(args)
        except SystemExit as exit_error:
            code = exit_code(exit_error, err)
    return subprocess.CompletedProcess(
        args=full_argv or ["slopmeister", *args],
        returncode=0 if code is None else int(code),
        stdout=out.getvalue(),
        stderr=err.getvalue(),
    )


def run_main(
    entry: Callable[[Sequence[str]], int],
    argv: Sequence[str],
    *,
    env: Mapping[str, str] | None = None,
    cwd: Path | str | None = None,
    input_text: str | bytes | None = None,
) -> subprocess.CompletedProcess[str]:
    """Invoke a main(argv) -> int entry point in-process and return a CompletedProcess."""
    return _invoke(entry, [str(item) for item in argv], (env, cwd, input_text), None)


def run_script(
    entry: Callable[[Sequence[str]], int],
    full_argv: Sequence[str],
    *,
    env: Mapping[str, str] | None = None,
    cwd: Path | str | None = None,
    input_text: str | bytes | None = None,
) -> subprocess.CompletedProcess[str]:
    """Invoke a script entry point with sys.argv set to full_argv (argv0 + args)."""
    argv = [str(item) for item in full_argv]
    return _invoke(entry, argv[1:], (env, cwd, input_text), argv)


def run_cli(
    argv: Sequence[str],
    *,
    env: Mapping[str, str] | None = None,
    cwd: Path | str | None = None,
    input_text: str | bytes | None = None,
) -> subprocess.CompletedProcess[str]:
    """Invoke slopmeister.cli.main(argv) in-process with isolated env, cwd and stdio."""
    return run_main(cli_main, argv, env=env, cwd=cwd, input_text=input_text)
