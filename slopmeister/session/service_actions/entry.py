"""Run the delivered supervisor with literal arguments."""

from contextlib import redirect_stdout
import json
import os
from pathlib import Path
import shutil
import stat
import sys
import tempfile

from service_actions.supervisor import main

from slopmeister.session import launch_identity

SYSTEM_TEMP = "/private/tmp" if sys.platform == "darwin" else "/tmp"


def _result_file(value: str):
    path = Path(value)
    if (
        not path.is_absolute()
        or ".." in path.parts
        or any(part.is_symlink() for part in path.parents)
        or any(ord(char) < 32 or ord(char) == 127 for char in value)
    ):
        raise ValueError("OUTPUT_FILE_UNSAFE")
    parent = path.parent.stat()
    if parent.st_uid != os.getuid() or stat.S_IMODE(parent.st_mode) != 0o700:
        raise ValueError("OUTPUT_FILE_UNSAFE")
    fd = launch_identity.open_nofollow(path, os.O_WRONLY | os.O_NONBLOCK | os.O_CLOEXEC)
    info = os.fstat(fd)
    if not (
        launch_identity.regular_file(info, owned=True)
        and stat.S_IMODE(info.st_mode) == 0o600
        and info.st_nlink == 1
        and info.st_size == 0
    ):
        os.close(fd)
        raise ValueError("OUTPUT_FILE_UNSAFE")
    return os.fdopen(fd, "w", encoding="utf-8")


def _read(args: list[str], action: str) -> int:
    """A read owns its result folder, so one allowed command is the action."""
    # An inherited TMPDIR can name another session's folder, so a read ignores it.
    folder = tempfile.mkdtemp(prefix="slopmeister-read.", dir=SYSTEM_TEMP)
    try:
        files = (
            tempfile.mkdtemp(prefix="slopmeister-asc.", dir=folder)
            if action == "asc-read"
            else None
        )
        fd, path = tempfile.mkstemp(prefix="result.", suffix=".json", dir=folder)
        with os.fdopen(fd, "w+", encoding="utf-8") as stream:
            with redirect_stdout(stream):
                status = main(args, files)
            stream.seek(0)
            result = json.load(stream)["result"]
        # Only a successful read keeps saved images.
        if files and (status or not os.listdir(files)):
            shutil.rmtree(files)
        print(json.dumps({"result": result, "result_file": path}), flush=True)
    except BaseException:
        # A read whose result line never reached the caller leaves nobody who could find its folder.
        shutil.rmtree(folder)
        raise
    return status


def _write(argv: list[str]) -> int:
    if len(argv) < 3 or argv[0] != "--output":
        print('{"result":"ARGUMENTS_NOT_SUPPORTED"}')
        return 1
    try:
        stream = _result_file(argv[1])
    except OSError, ValueError:
        print('{"result":"OUTPUT_FILE_UNSAFE"}')
        return 1
    with stream, redirect_stdout(stream):
        return main(argv[2:])


if __name__ == "__main__":
    action = Path(__file__).parent.name
    if action.endswith("-write"):
        raise SystemExit(_write(sys.argv[1:]))
    raise SystemExit(_read(sys.argv[1:], action))
