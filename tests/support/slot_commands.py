from pathlib import Path
import shlex
import shutil
import socket
import subprocess

from tests.integration.launch.helpers import ROOT, executable, machine, target
from tests.support.repos import git


def _port() -> int:
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    port = listener.getsockname()[1]
    listener.close()
    return port


def _world(tmp_path, *, native=False):
    world = machine(tmp_path)
    if not native:
        ps = shlex.quote(shutil.which("ps"))
        executable(
            tmp_path / "bin/ps",
            f'#!/bin/sh\n[ "$*" = "-axo pid=,tty=,comm=" ] && exit 0\nexec {ps} "$@"\n',
        )
    repository = target(tmp_path / "repo")
    plot = world.root / "plots/slopmeister/plot.toml"
    plot.parent.mkdir(parents=True, exist_ok=True)
    plot.write_text(
        '[plot]\nbase = "code"\n\n[target]\ntasks = "manual"\n'
        '\n[target.repository]\ncommit = "allow"\n\n[slots]\nmax = 2\n'
        f"\n[slots.ports]\nWEB = {_port() - 1}\n"
    )
    executable(tmp_path / "bin/docker", "#!/bin/sh\nexit 1\n")
    env = dict(world.env, SLOT_STATE_DIR=str(tmp_path / "slots"))
    return world, repository, env


def _docker_script(log: Path, container: Path, network: Path) -> str:
    return (
        "#!/bin/sh\n"
        f"echo \"$*\" >> '{log}'\n"
        'case "$1" in\n'
        "  info) exit 0 ;;\n"
        "  compose)\n"
        "    shift\n"
        "    manifest=\n"
        "    while [ $# -gt 0 ]; do\n"
        '      [ "$1" = -f ] && manifest=$2\n'
        "      shift\n"
        "    done\n"
        '    [ -f "$manifest" ] || exit 91\n'
        f"    touch '{container}' '{network}'\n"
        "    exit 0 ;;\n"
        f"  ps) [ -f '{container}' ] && printf 'c1\\tfixture-api\\tUp 1 second\\n'; exit 0 ;;\n"
        "  volume) exit 0 ;;\n"
        "  network)\n"
        f"    [ \"$2\" = ls ] && {{ [ -f '{network}' ] && "
        "printf 'n1\\tfixture-default\\n'; exit 0; }\n"
        f"    [ \"$2\" = rm ] && rm -f '{network}'\n"
        "    exit 0 ;;\n"
        f"  rm) rm -f '{container}'; exit 0 ;;\n"
        "esac\n"
        "exit 1\n"
    )


def _compose_world(tmp_path):
    world, repository, env = _world(tmp_path)
    manifest = repository / "docker/compose.yml"
    manifest.parent.mkdir()
    manifest.write_text("services: {}\n")
    git(repository, "add", "docker/compose.yml")
    git(repository, "commit", "-q", "-m", "Add stack")
    plot = world.root / "plots/slopmeister/plot.toml"
    plot.write_text(
        plot.read_text().replace("max = 2\n", 'max = 2\ncompose = "docker/compose.yml"\n')
    )
    log = tmp_path / "docker.log"
    container, network = tmp_path / "container", tmp_path / "network"
    executable(tmp_path / "bin/docker", _docker_script(log, container, network))
    return world, repository, env, log


def _task(env, *args, input_text=""):
    return subprocess.run(
        ["task", *args],
        cwd=ROOT,
        env=env,
        input=input_text,
        capture_output=True,
        text=True,
        timeout=90,
    )
