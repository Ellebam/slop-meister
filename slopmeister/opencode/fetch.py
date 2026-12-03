"""Start OpenCode through op run with only its missing provider keys resolved.

The shell that runs a launch or resume command may have gained or lost keys, and the OpenCode
configuration may have changed, after the command was written. So this command chooses the keys
when it runs. It takes `--` and the OpenCode command.
"""

from collections.abc import Sequence
import json
import os
import sys

from slopmeister.opencode.native import Blocked, fetched, require_provider
from slopmeister.paths import ROOT
from slopmeister.session.secret_run import INSIDE

# op run resolves every reference in its environment, so the other references cross it
# hex-encoded in this variable, which keeps their names out of the process arguments.
STASH = "SLOPMEISTER_OPENCODE_REFERENCES"
RESTORE = "--restore"


def command(*args: str) -> list[str]:
    """This command, isolated from the working directory it starts in."""
    return [sys.executable, "-I", str(ROOT / "bin/slopmeister"), "opencode-start", *args, "--"]


def main(argv: Sequence[str]) -> int:
    if argv[0] == RESTORE:
        restore(list(argv[2:]))
    opencode = list(argv[1:])
    # The launch checks this too, but the shell that runs a resume command may lack a key.
    try:
        require_provider(os.environ)
    except Blocked as blocked:
        sys.stderr.write(f"slopmeister opencode-start: {blocked}\n")
        return 1
    # A key or launcher variable the running shell sets is used as it is, so it needs no fetch.
    wanted = fetched(os.environ)
    if not wanted:
        os.execvp(opencode[0], opencode)
    others = {
        name: value for name, value in os.environ.items() if value.strip().startswith("op://")
    }
    env = {name: value for name, value in os.environ.items() if name not in others} | wanted
    env[STASH] = json.dumps(others).encode().hex()
    os.execvpe("op", ["op", "run", "--", *command(RESTORE), *opencode], env)


def restore(opencode: list[str]) -> None:
    """Inside op run, the other references reach OpenCode unresolved."""
    others = json.loads(bytes.fromhex(os.environ.pop(STASH, "")) or b"{}")
    # The op run marker would refuse the worker's own op tier-two later, so it ends here.
    os.environ.pop(INSIDE, None)
    os.environ.update(others)
    os.execvp(opencode[0], opencode)
