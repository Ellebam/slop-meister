from pathlib import Path
import shlex
import shutil
import subprocess
import sys

from slopmeister.workstation import manifest
from tests.support.fakes import fake_binary

ROOT = Path(__file__).resolve().parents[2]
# Mirrors plots/home/bin/op, which runs isolated and passes its own path as argv[0].
BOOTSTRAP = (
    "import os,sys; sys.path.insert(0, LIBRARY); sys.argv = sys.argv[1:]; "
    "from slopmeister.session import secret_env,secret_run; "
    "secret_env.sys.platform=os.environ.get('TEST_OP_PLATFORM',sys.platform); "
    "secret_env.os.confstr=lambda _: MAC_ROOT; "
    "sys.exit(secret_run.main(sys.argv[1:]))"
)
REAL_OP = (
    'echo "$* token=${OP_SERVICE_ACCOUNT_TOKEN:-none}" >> "$HOME/real-op.log"\n'
    'if [ "$1" = run ]; then shift; while [ "$1" != -- ]; do shift; done; shift; exec "$@"; fi'
)


def installed(tmp_path: Path) -> tuple[Path, str]:
    """A home with the op library the installer copies, and a PATH with this op before the real."""
    home = tmp_path / "home"
    for entry in manifest.COMMON:
        if entry.destination.startswith(manifest.OP_LIBRARY):
            target = home / entry.destination
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / entry.source, target)
    (home / "runtime").mkdir(mode=0o700)
    bootstrap = BOOTSTRAP.replace("MAC_ROOT", repr(str(home / "runtime")))
    bootstrap = bootstrap.replace("LIBRARY", repr(str(home / manifest.OP_LIBRARY)))
    own = fake_binary(
        tmp_path / "bin",
        "op",
        f'exec "{sys.executable}" -B -I -c {shlex.quote(bootstrap)} "$0" "$@"',
    )
    fake_binary(tmp_path / "real", "op", REAL_OP)
    return home, f"{own.parent}:{tmp_path / 'real'}:/usr/bin:/bin"


def op(machine, *args: str) -> subprocess.CompletedProcess[str]:
    env = {"HOME": str(machine.home), "PATH": machine.path, "SLOPMEISTER_SECRET_BROKER": "1"}
    env["SECRET_ASK_REASON"] = "Deploy the host"
    env.update({"XDG_RUNTIME_DIR": str(machine.home / "runtime"), **machine.extra_env})
    return subprocess.run(
        ["op", *args], capture_output=True, text=True, env=env, cwd=machine.home, timeout=30
    )


PIPE = 'printf "%s" "$DEMO" | env -u DEMO ssh -T -o BatchMode=yes "$@"'


def real_calls(machine) -> list[str]:
    log = machine.home / "real-op.log"
    return log.read_text().splitlines() if log.exists() else []
