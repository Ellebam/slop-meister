"""The dedicated SSH route to the Linux agent host, see docs/remote-dispatch.md.

The configuration file declares each permitted alias on its own Host line. A wildcard block only
carries defaults, so it is never an alias.
"""

import errno
import grp
import os
from pathlib import Path
import pwd
import re
import stat

from slopmeister.session.hosts import regular

ALIAS = re.compile(r"[a-z0-9][a-z0-9-]*")
INCLUDE = re.compile(r"\s*include[\s=]", re.IGNORECASE)
CONFIG = ".ssh/slopmeister-remote.conf"
# The kernel follows at most 40 links in one path.
MAX_LINKS = 40
# No agent, forwarding, shared connection, password or terminal: the key alone authenticates.
OPTIONS = (
    "BatchMode=yes",
    "IdentityAgent=none",
    "IdentitiesOnly=yes",
    "StrictHostKeyChecking=yes",
    "ForwardAgent=no",
    "ForwardX11=no",
    "ClearAllForwardings=yes",
    "ControlMaster=no",
    "ControlPath=none",
    "PasswordAuthentication=no",
    "KbdInteractiveAuthentication=no",
    "PreferredAuthentications=publickey",
    "RequestTTY=no",
    "ConnectTimeout=8",
    "ServerAliveInterval=5",
    "ServerAliveCountMax=2",
)


def _private_group(gid: int) -> bool:
    """Tell whether only this account is in the group, as a user private group under umask 002."""
    try:
        me = pwd.getpwuid(os.getuid())
        members = set(grp.getgrgid(gid).gr_mem)
        others = [
            user for user in pwd.getpwall() if user.pw_gid == gid and user.pw_uid != me.pw_uid
        ]
    except KeyError:
        return False
    return gid == me.pw_gid and members <= {me.pw_name} and not others


def shq(value: str) -> str:
    """Single-quote a value for the remote login shell, the idiom the launch receipts pin."""
    return "'" + value.replace("'", "'\\''") + "'"


def config_path(home: Path) -> Path:
    return home / CONFIG


def _owned(path: Path, what: str) -> None:
    info = path.stat()
    # In a sticky folder of root, as /tmp, another account cannot rename or remove this entry.
    shared = info.st_uid == 0 and stat.S_ISDIR(info.st_mode) and info.st_mode & stat.S_ISVTX
    # Debian's OpenSSH also accepts an own folder that only its owner's private group can write.
    own_group = (
        info.st_mode & 0o022 == 0o020
        and stat.S_ISDIR(info.st_mode)
        and info.st_uid == os.getuid()
        and _private_group(info.st_gid)
    )
    if info.st_uid not in (os.getuid(), 0) or (info.st_mode & 0o022 and not (shared or own_group)):
        raise ValueError(f"unsafe {what}, another account can write {path}")


def private(start: Path, relative: Path, what: str) -> None:
    """Refuse a path another account could change, the check OpenSSH skips for a -F file.

    Each folder on the way, also through links, can replace its entry, so each one is checked.
    A missing entry fails the walk, since a file created there later would skip this check.
    """
    current, pending, links = start, list(relative.parts), 0
    if start.is_symlink():
        # Whoever can write the folder of a linked start can replace it, which OpenSSH also checks.
        current, pending = start.parent, [start.name, *pending]
    while pending:
        _owned(current, what)
        part = pending.pop(0)
        entry = current.parent if part == ".." else current / part
        if not entry.is_symlink():
            if not entry.exists():
                raise FileNotFoundError(errno.ENOENT, f"missing {what}", str(start / relative))
            current = entry
            continue
        # In a shared sticky folder, the owner of a link can replace it.
        if entry.lstat().st_uid not in (os.getuid(), 0):
            raise ValueError(f"unsafe {what}, another account owns the link {entry}")
        links += 1
        if links > MAX_LINKS:
            raise ValueError(f"unsafe {what}, too many links in {start / relative}")
        target = Path(os.readlink(entry))
        if target.is_absolute():
            current = Path(target.anchor)
        pending = [*target.relative_to(target.anchor).parts, *pending]
    _owned(current, what)


def aliases(home: Path) -> list[str]:
    """Every alias with its own Host line, in file order, without wildcard blocks."""
    private(home, Path(CONFIG), "SSH route")
    with regular(config_path(home)) as stream:
        lines = stream.read().decode().splitlines()
    # An included file escapes the check above, so the route file holds every setting itself.
    if any(INCLUDE.match(line) for line in lines):
        raise ValueError(f"unsafe SSH route, {config_path(home)} must not include another file")
    rows = [line.partition("#")[0].split() for line in lines]
    return [
        row[1]
        for row in rows
        if len(row) == 2 and row[0].lower() == "host" and ALIAS.fullmatch(row[1])
    ]


def argv(home: Path, alias: str, command: str) -> list[str]:
    """The ssh command that runs one zsh login command on a declared alias."""
    if alias not in aliases(home):
        raise ValueError(
            f"SSH alias {alias} is not declared by its own Host line in {config_path(home)}"
        )
    options = [part for option in OPTIONS for part in ("-o", option)]
    remote = " ".join(shq(value) for value in ["/bin/zsh", "-lc", command])
    return ["ssh", "-F", str(config_path(home)), *options, "--", alias, remote]
