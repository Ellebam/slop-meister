"""The machines of this setup and the one that runs each optional part, see docs/agent-hosts.md.

`~/.config/slopmeister/hosts.json` is an Ansible inventory in JSON, so the deploy tasks and the
session clients read one file. A client takes only the host name of a part's group.
"""

import json
import os
from pathlib import Path
import re
import stat
from typing import BinaryIO

HOSTS = ".config/slopmeister/hosts.json"
HOST_ALIAS = ".config/slopmeister/host"
ALIAS = re.compile(r"[a-z0-9][a-z0-9-]{0,31}")
MAX_BYTES = 65536
ALIAS_BYTES = 34


def regular(path: Path) -> BinaryIO:
    """Open without blocking, so a named pipe in the user's folder cannot hang a client."""
    stream = os.fdopen(os.open(path, os.O_RDONLY | os.O_NONBLOCK), "rb")
    if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
        stream.close()
        raise ValueError(f"{path} is not a regular file")
    return stream


def _only_mine(stream: BinaryIO, what: str) -> None:
    """The alias and the hosts file choose where answers go, so only this account may write them."""
    info = os.fstat(stream.fileno())
    if info.st_uid != os.getuid() or info.st_mode & 0o022:
        raise ValueError(f"unsafe {what}, another account can write it")


def own(home: Path) -> str:
    """This machine's alias, the name the hosts file gives it."""
    invalid = f"missing or invalid machine alias in ~/{HOST_ALIAS}"
    try:
        stream = regular(home / HOST_ALIAS)
    except OSError, ValueError:
        raise ValueError(invalid) from None
    with stream:
        _only_mine(stream, f"machine alias ~/{HOST_ALIAS}")
        label = stream.read(ALIAS_BYTES).decode("ascii", "replace").removesuffix("\n")
    if not ALIAS.fullmatch(label):
        raise ValueError(invalid)
    return label


def host(home: Path, part: str) -> str | None:
    """The one machine in a part's group, or None where the part is not set up."""
    return named(home / HOSTS, part)


def _mapping(value: object) -> object:
    """Ansible reads an empty YAML value, JSON null, as an empty mapping."""
    return {} if value is None else value


def _group(data: bytes, part: str) -> tuple[dict, list[str]]:
    inventory = json.loads(data) if len(data) <= MAX_BYTES else None
    # Ansible adds `all` when the file leaves it out.
    top = _mapping(inventory.get("all"))
    children = _mapping(top.get("children"))
    # Ansible accepts an `all` group without children and an empty group, which hold no machine.
    if not isinstance(_mapping(top.get("hosts")), dict) or not isinstance(children, dict):
        raise TypeError("all")
    # Ansible also reads a group declared beside `all`, and joins both declarations.
    declared = [_mapping(found[part]) for found in (children, inventory) if part in found]
    if len(declared) > 1:
        raise TypeError(part)
    group = declared[0] if declared else {}
    machines = _mapping(group.get("hosts"))
    if not isinstance(machines, dict):
        raise TypeError(part)
    # Ansible drops a machine whose variables are no mapping, so its play would select none.
    if any(value is not None and not isinstance(value, dict) for value in machines.values()):
        raise TypeError(part)
    return group, list(machines.keys())


def named(path: Path, part: str, keep: Path | None = None) -> str | None:
    """The same answer for a hosts file at any path, which the deploy task checks first.

    `keep` receives the checked bytes, so a deploy reads them and never the file again.
    """
    try:
        stream = regular(path)
    except FileNotFoundError as error:
        if path.is_symlink():
            raise ValueError(f"invalid hosts file {path}, its link has no target") from error
        return None
    with stream:
        _only_mine(stream, f"hosts file {path}")
        data = stream.read(MAX_BYTES + 1)
    try:
        group, names = _group(data, part)
    except (ValueError, KeyError, TypeError, AttributeError) as error:
        raise ValueError(f"invalid hosts file {path}, see docs/agent-hosts.md") from error
    # Ansible also deploys to the machines of a nested group, which this reader does not follow.
    # Ansible reads an empty or null child mapping as no child group.
    nested = group.get("children") not in (None, {})
    if not names and not nested:
        return None
    if len(names) != 1 or nested or not ALIAS.fullmatch(names[0]):
        raise ValueError(f"the hosts file {path} must name one machine alias for {part}")
    if keep is not None:
        keep.write_bytes(data)
    return names[0]
