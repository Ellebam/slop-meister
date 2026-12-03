"""The installed CLI uses private OS roots while its command retains session settings."""

from pathlib import Path
import subprocess
import sys

import pytest

from tests.support.fakes import fake_binary
from tests.support.installed_op import REAL_OP, op

PROBE = 'printf "%s\n" "$TMPDIR|${XDG_RUNTIME_DIR-unset}" > "$HOME/op-root"\n'
CHILD = ["sh", "-c", 'printf "%s\n" "${TMPDIR-unset}|${XDG_RUNTIME_DIR-unset}"']


@pytest.mark.parametrize("route", ["tier-one", "tier-two", "desktop", "direct"])
@pytest.mark.parametrize("temporary", [None, "", "session temp $(literal)"])
def test_cli_root_does_not_replace_the_commands_root(machine, route, temporary):
    if temporary is not None:
        machine.extra_env["TMPDIR"] = temporary
    fake_binary(Path(machine.path.split(":")[1]), "op", PROBE + REAL_OP)
    args = ["run", "--env-file=one.env", "--", *CHILD]
    if route == "tier-two":
        args = ["tier-two", "--", "op", "run", "--env-file=two.env", "--", *CHILD]
    elif route == "desktop":
        args = ["desktop", "--", "op", *args]
    elif route == "direct":
        args = ["run", "--", *CHILD]
    done = op(machine, *args)
    assert done.returncode == 0, done.stderr
    runtime = str(machine.home / "runtime")
    assert done.stdout.strip() == f"{temporary if temporary is not None else 'unset'}|{runtime}"
    if route == "direct":
        assert not (machine.home / "op-root").exists()
    else:
        assert (machine.home / "op-root").read_text().strip() == f"{runtime}|{runtime}"


@pytest.mark.skipif(sys.platform != "linux", reason="Linux requires XDG_RUNTIME_DIR")
@pytest.mark.parametrize("shape", ["unset", "empty", "mode", "relative", "symlink", "workspace"])
def test_unsafe_linux_runtime_refuses_before_real_op(machine, shape):
    runtime = machine.home / "runtime"
    env = dict(HOME=str(machine.home), PATH=machine.path, SLOPMEISTER_SECRET_BROKER="1")
    env.update(machine.extra_env, XDG_RUNTIME_DIR=str(runtime))
    match shape:
        case "unset":
            env.pop("XDG_RUNTIME_DIR")
        case "empty":
            env["XDG_RUNTIME_DIR"] = ""
        case "mode":
            runtime.chmod(0o755)
        case "relative":
            env["XDG_RUNTIME_DIR"] = "runtime"
        case "symlink":
            (machine.home / "link").symlink_to(runtime, target_is_directory=True)
            env["XDG_RUNTIME_DIR"] = str(machine.home / "link")
        case "workspace":
            env["SLOPMEISTER_SESSION_WORKSPACE"] = str(runtime)
    done = subprocess.run(
        ["op", "--version"], env=env, cwd=machine.home, capture_output=True, text=True, timeout=5
    )
    assert done.returncode == 2 and "private temporary root" in done.stderr
    assert not (machine.home / "real-op.log").exists()


def test_unmarked_cli_keeps_its_original_environment(machine):
    machine.extra_env.update(SLOPMEISTER_SECRET_BROKER="0", TMPDIR="original")
    fake_binary(Path(machine.path.split(":")[1]), "op", PROBE + REAL_OP)
    done = op(machine, "--version")
    assert done.returncode == 0, done.stderr
    assert (machine.home / "op-root").read_text().strip().startswith("original|")


@pytest.mark.parametrize("runtime", [None, "", "original runtime"])
def test_mac_cli_restores_the_commands_runtime_variable(machine, runtime):
    machine.extra_env.update(TEST_OP_PLATFORM="darwin", TMPDIR="session")
    fake_binary(Path(machine.path.split(":")[1]), "op", PROBE + REAL_OP)
    command = ["op", "run", "--", *CHILD]
    if runtime is None:
        command = ["env", "-u", "XDG_RUNTIME_DIR", *command]
    else:
        machine.extra_env["XDG_RUNTIME_DIR"] = runtime
    done = op(machine, "desktop", "--", *command)
    assert done.returncode == 0, done.stderr
    assert done.stdout.strip() == f"session|{runtime if runtime is not None else 'unset'}"
    private = str(machine.home / "runtime")
    assert (machine.home / "op-root").read_text().strip() == f"{private}|{private}"


def test_empty_desktop_run_does_not_print_the_environment(machine):
    body = (
        'shift; while [ "$1" != -- ]; do shift; done; shift\n'
        '[ "$#" -gt 0 ] || { echo "expected a command" >&2; exit 1; }\n'
        'exec "$@"'
    )
    fake_binary(Path(machine.path.split(":")[1]), "op", body)
    machine.extra_env["PROBE_SESSION_VALUE"] = "must-not-print"
    done = op(machine, "desktop", "--", "op", "run", "--env-file=two.env", "--")
    assert done.returncode == 1 and "expected a command" in done.stderr
    assert done.stdout == ""
