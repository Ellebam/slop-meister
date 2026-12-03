from pathlib import Path
import shutil
import subprocess

import pytest

from tests.integration.vault import subprocess_env

ROOT = Path(__file__).resolve().parents[2]
SYNC = ROOT / "plots/home/drive/drive-sync.sh"
SHELLS = tuple(
    dict.fromkeys(
        str(Path(shell).resolve()) for shell in ("/bin/bash", shutil.which("bash") or "/bin/bash")
    )
)
STAND_IN = """#!/bin/bash
if [ "$1" = version ]; then echo "rclone v${FAKE_VERSION:-1.75.1}"; exit 0; fi
printf '%s\\n' "$@" > "$FAKE_LOG"
printf '%s' "${FAKE_STDOUT:-}"
printf '%s' "${FAKE_STDERR:-}" >&2
exit "${FAKE_EXIT:-0}"
"""


class World:
    def __init__(self, root: Path, shell: str) -> None:
        self.command = [shell, str(SYNC)]
        self.vault, self.documents = root / "vault", root / "My Drive"
        self.state, self.log = root / "state", root / "rclone.args"
        (root / "bin").mkdir()
        rclone = root / "bin/rclone"
        rclone.write_text(STAND_IN)
        rclone.chmod(0o755)
        self.env = subprocess_env() | {
            "PATH": f"{root / 'bin'}:/usr/bin:/bin",
            "HOME": str(root / "home"),
            "SLOPMEISTER_VAULT": str(self.vault),
            "DRIVE_SYNC_DOCUMENTS": str(self.documents),
            "DRIVE_SYNC_REMOTE": "drive:",
            "DRIVE_SYNC_STATE": str(self.state),
            "FAKE_LOG": str(self.log),
        }

    def run(self, *args: str, **env: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [*self.command, *args],
            env={**self.env, **env},
            capture_output=True,
            text=True,
            check=False,
        )

    def recorded(self) -> str:
        return self.log.read_text() if self.log.exists() else ""


@pytest.fixture(params=SHELLS)
def world(tmp_path: Path, request: pytest.FixtureRequest) -> World:
    return World(tmp_path, request.param)
