"""Run one Orca command and read its JSON result, for mail a hook sends to a bot."""

import json
import subprocess

from slopmeister.session.prompt_record import SEND_SECONDS, orca


def _orca(*args: str, stdin: str = "", env: dict[str, str] | None = None) -> dict | None:
    """Orca's result, or None for any failure."""
    binary = orca()
    if binary is None:
        return None
    done = subprocess.run(
        [binary, *args, "--json"],
        input=stdin.encode(),
        capture_output=True,
        timeout=SEND_SECONDS,
        check=False,
        env=env,
    )
    try:
        answer = json.loads(done.stdout)
    except ValueError:
        return None
    if done.returncode or not isinstance(answer, dict) or not answer.get("ok"):
        return None
    result = answer.get("result")
    return result if isinstance(result, dict) else None
