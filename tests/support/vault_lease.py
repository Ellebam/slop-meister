import fcntl
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[2]
LOCK = ROOT / "plots/vault/bin/vault-lock.py"
LOAD = f"""import importlib.util
spec = importlib.util.spec_from_file_location('lease', {str(LOCK)!r})
lease = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lease)
lease.COMMAND_TIMEOUT = 0.2
lease.KILL_GRACE = 0.2
raise SystemExit(lease.main())
"""


def command(root: Path, body: str) -> tuple[list[str], Path]:
    git = root / "vault.git"
    git.mkdir()
    writer = root / "slopmeister-vault"
    writer.write_text(f"#!{sys.executable}\n" + body)
    writer.chmod(0o755)
    return [
        sys.executable,
        "-c",
        LOAD.replace("lease.COMMAND_TIMEOUT = 0.2", "lease.COMMAND_TIMEOUT = 5"),
        "--git-dir",
        str(git),
        "--kind",
        "manual",
        "--",
        str(writer),
    ], git


def busy(git: Path) -> bool:
    with (git / "slopmeister-coordination/commit.lock").open("r+") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
    return False
