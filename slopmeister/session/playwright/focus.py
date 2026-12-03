"""Give the front back to the operator's app after a Mac launch of the agent Chrome.

A Chrome that the page tool launches activates itself when its first window opens, so the
operator's keystrokes would land in it. The process ID decides, because the operator's own
Chrome has the same app name and bundle.
"""

from pathlib import Path
import re
import subprocess
import sys

# Seconds one macOS helper may take before the restore gives up.
HELPER_SECONDS = 5
ACTIVATE = (
    'ObjC.import("AppKit"); function run(argv) {'
    " var app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(Number(argv[0]));"
    ' return app.isNil() ? "gone" : String(app.activateWithOptions(0)); }'
)
FRONT_PID = re.compile(r'"pid"=(\d+)')


def helper(arguments: list[str]) -> str:
    try:
        done = subprocess.run(arguments, capture_output=True, text=True, timeout=HELPER_SECONDS)
    except OSError, subprocess.TimeoutExpired:
        return ""
    return done.stdout


def front() -> int | None:
    if sys.platform != "darwin":
        return None
    asn = helper(["lsappinfo", "front"]).strip()
    found = FRONT_PID.search(helper(["lsappinfo", "info", "-only", "pid", asn])) if asn else None
    return int(found.group(1)) if found else None


def restore(before: int | None, folder: Path) -> None:
    """Activate `before` again only when the Chrome of profile `folder` took the front."""
    if before is None:
        return
    now = front()
    if now is None:
        return
    # An app the operator chose during the launch keeps the front. The flag must end at the
    # folder, so the Chrome of a profile whose name extends this one does not count.
    command = helper(["ps", "-o", "command=", "-p", str(now)])
    if not re.search(re.escape(f"--user-data-dir={folder}") + r"(\s|$)", command):
        return
    helper(["osascript", "-l", "JavaScript", "-e", ACTIVATE, str(before)])
