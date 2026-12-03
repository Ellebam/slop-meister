from pathlib import Path
import subprocess

from tests.integration.vault import subprocess_env

ROOT = Path(__file__).resolve().parents[2]
COMMAND = [str(ROOT / "bin/slopmeister"), "vault", "lint"]


def run(vault: Path, *args: str, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        COMMAND + list(args),
        env=subprocess_env()
        | {
            "HOME": str(vault.parent / "home"),
            "SLOPMEISTER_VAULT": str(vault),
        },
        capture_output=True,
        text=True,
        cwd=cwd,
    )
