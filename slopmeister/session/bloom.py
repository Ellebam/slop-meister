"""Publish every worktree's ignored Bloom through Grove, or keep its local path."""

import argparse
import base64
import html
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys

from slopmeister.session import bloom_storage as store
from slopmeister.session import git_environment, launch_identity, remote_ssh

HOST_COMMAND = ("/usr/local/bin/grove", "receive")
HOST_CONFIG = Path("/etc/slopmeister/grove.json")
COMMAND_SECONDS = 30
MAX_RECEIPT_BYTES = 1024
UNEXPECTED_ENTRY_EXIT = 65
UNEXPECTED_ENTRY = "GROVE_UNEXPECTED_ENTRY"
MAC_SETUP = (
    "check ~/.config/slopmeister/grove.json and its pinned SSH alias; "
    "follow docs/agent-hosts.md#grove, then run bin/slopmeister workstation doctor"
)


def _git(root: Path, *args: str) -> str:
    if git_environment.redirect():
        raise ValueError("Bloom refuses Git repository redirection")
    result = subprocess.run(
        ["git", "-C", str(root), *args],
        capture_output=True,
        text=True,
        timeout=COMMAND_SECONDS,
        env=git_environment.child(),
    )
    if result.returncode:
        raise ValueError(f"Git {args[0]} failed for the owning worktree")
    return result.stdout.strip()


def _source(root: Path, page: Path) -> tuple[Path, bytes]:
    if root != Path(_git(root, "rev-parse", "--show-toplevel")).resolve():
        raise ValueError("name the owning worktree root")
    page = page if page.is_absolute() else root / page
    relative = page.relative_to(root)
    if ".." in relative.parts or any(ord(char) < 32 for char in str(page)):
        raise ValueError("unsafe page path")
    if not re.fullmatch(r"bloom-[a-z0-9-]+\.html", page.name):
        raise ValueError("page name must be bloom-<topic>.html")
    if _git(root, "ls-files", "--", ":(literal)" + str(relative)):
        raise ValueError("Bloom page must not be tracked")
    _git(root, "check-ignore", "--", str(relative))
    if Path(_git(page.parent, "rev-parse", "--show-toplevel")).resolve() != root:
        raise ValueError("page belongs to another repository")
    with store.directory(page.parent) as parent:
        descriptor = launch_identity.open_nofollow(
            page.name, os.O_RDONLY | os.O_NONBLOCK, dir_fd=parent
        )
        with os.fdopen(descriptor, "rb") as stream:
            info = os.fstat(stream.fileno())
            if not launch_identity.regular_file(info) or info.st_nlink != 1:
                raise ValueError("Bloom page must be a regular file without links")
            data = store.read_page(stream)
    return page, data


def _config(path: Path) -> dict:
    flags = os.O_RDONLY | os.O_NONBLOCK
    with store.directory(path.parent) as parent:
        descriptor = launch_identity.open_nofollow(path.name, flags, dir_fd=parent)
        with os.fdopen(descriptor, "rb") as stream:
            info = os.fstat(stream.fileno())
            if (
                not launch_identity.regular_file(info)
                or info.st_uid not in (0, os.getuid())
                or info.st_mode & 0o022
            ):
                raise ValueError("unsafe Grove settings")
            data = stream.read(MAX_RECEIPT_BYTES + 1)
    if len(data) > MAX_RECEIPT_BYTES:
        raise ValueError("Grove settings are oversized")
    config = json.loads(data)
    if not isinstance(config, dict) or set(config) - {"base_url", "directory", "host"}:
        raise ValueError("invalid Grove settings")
    url = config.get("base_url")
    if not isinstance(url, str) or len(url) > 256 or any(ord(char) < 33 for char in url):
        raise ValueError("Grove requires its HTTPS base URL")
    pattern = r"https://[a-z0-9][a-z0-9.-]*\.ts\.net:8443/?"
    if not re.fullmatch(pattern, url):
        raise ValueError("Grove requires a tailnet HTTPS origin on port 8443")
    config["base_url"] = url.rstrip("/")
    return config


def _send(data: bytes, config: dict) -> str:
    command = list(HOST_COMMAND)
    if platform.system() == "Darwin":
        try:
            command = remote_ssh.argv(
                Path.home(),
                config.get("host", ""),
                " ".join(remote_ssh.shq(p) for p in HOST_COMMAND),
            )
        except OSError, ValueError:
            raise ValueError(MAC_SETUP) from None
    try:
        result = subprocess.run(
            command,
            input=data,
            capture_output=True,
            timeout=COMMAND_SECONDS,
            env=git_environment.child(),
        )
    except subprocess.TimeoutExpired:
        raise ValueError("Grove intake timed out") from None
    if result.returncode == UNEXPECTED_ENTRY_EXIT:
        raise ValueError(UNEXPECTED_ENTRY)
    if result.returncode:
        raise ValueError("Grove intake failed")
    if len(result.stdout) > MAX_RECEIPT_BYTES:
        raise ValueError("Grove returned an oversized receipt")
    receipt = result.stdout.decode("utf-8", errors="replace").strip()
    expected = re.escape(config["base_url"]) + r"/[0-9a-f]{32}\.html"
    if not re.fullmatch(expected, receipt):
        raise ValueError("Grove returned an invalid publication URL")
    return receipt


def _publish(args: argparse.Namespace) -> int:
    root = Path(args.worktree).resolve()
    baseline = _git(root, "status", "--porcelain", "--untracked-files=all")
    page, data = _source(root, Path(args.page))
    link = str(page)
    config = None
    try:
        config = _config(Path(args.config))
        link = _send(data, config)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        detail = MAC_SETUP if platform.system() == "Darwin" and config is None else str(error)
        print(
            f"Grove unavailable; no verified Grove link; kept the page locally: {detail}",
            file=sys.stderr,
        )
    if _git(root, "status", "--porcelain", "--untracked-files=all") != baseline:
        raise ValueError("owning worktree status changed during publication")
    print(link)
    return 0


SHOTS_STYLE = (
    "body{margin:0;font:16px system-ui,sans-serif;background:#111;color:#eee}"
    "h1{font-size:1.2rem;margin:1rem}figure{margin:0 0 1.5rem}"
    "figure img{display:block;max-width:100%;height:auto}"
    "figcaption{padding:.4rem 1rem;font-size:.9rem;overflow-wrap:anywhere}"
    "figure>.close{display:none}figure:target{position:fixed;inset:0;margin:0;overflow:auto;"
    "background:#000;z-index:1}figure:target img{max-width:none}"
    "figure:target>.close{display:block;position:sticky;top:0;left:0;padding:.8rem 1rem;"
    "background:#000;color:#fff}"
)


def _shots(args: argparse.Namespace) -> int:
    """Print one phone page of screenshots. Tapping one shows it at full size without script."""
    # Imported here so the Grove host runtime keeps its fixed module set.
    from slopmeister.session.decision_board.validation import image_type

    title = html.escape(args.title)
    parts = [
        '<!doctype html><html lang="en"><meta charset="utf-8">',
        '<meta name="viewport" content="width=device-width, initial-scale=1">',
        f"<title>{title}</title><style>{SHOTS_STYLE}</style><h1>{title}</h1>",
    ]
    total = 0
    for index, name in enumerate(args.images, 1):
        with open(name, "rb") as stream:
            total += os.fstat(stream.fileno()).st_size
            if total > store.MAX_BYTES:
                raise ValueError(
                    "screenshots exceed Grove's 64 MiB bound; no Grove link was verified"
                )
            data = stream.read(store.MAX_BYTES + 1)
        try:
            kind = image_type(data)
        except ValueError as error:
            raise ValueError(f"{name}: {error}") from None
        label = html.escape(Path(name).name)
        source = f"data:{kind};base64,{base64.b64encode(data).decode()}"
        parts.append(
            f'<figure id="shot-{index}"><a class="close" href="#">Close</a>'
            f'<a href="#shot-{index}"><img src="{source}" alt="{label}"></a>'
            f"<figcaption>{label}</figcaption></figure>"
        )
    page = "".join(parts).encode()
    if len(page) > store.MAX_BYTES:
        raise ValueError("the page exceeds Grove's 64 MiB bound; no Grove link was verified")
    sys.stdout.buffer.write(page)
    return 0


def _host(args: argparse.Namespace) -> int:
    config = _config(Path(args.config))
    folder = config.get("directory")
    if not isinstance(folder, str):
        raise ValueError("Grove settings require the absolute page directory")
    if args.command == "receive":
        try:
            name = store.publish(Path(folder), store.read_page(sys.stdin.buffer))
        except store.UnexpectedEntries:
            print(UNEXPECTED_ENTRY, file=sys.stderr)
            return UNEXPECTED_ENTRY_EXIT
        print(config["base_url"] + "/" + name)
    else:
        removed, size = store.cleanup(Path(folder))
        print(f"Grove cleanup: removed {removed} pages; retained {size} bytes")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="bloom")
    commands = parser.add_subparsers(dest="command", required=True)
    shots = commands.add_parser("shots")
    shots.add_argument("--title", required=True)
    shots.add_argument("images", nargs="+")
    for name in ("publish", "receive", "cleanup"):
        command = commands.add_parser(name)
        default = HOST_CONFIG
        if name == "publish" and platform.system() == "Darwin":
            default = Path.home() / ".config/slopmeister/grove.json"
        command.add_argument("--config", default=str(default))
        if name == "publish":
            command.add_argument("--worktree", required=True)
            command.add_argument("--page", required=True)
    args = parser.parse_args(argv)
    try:
        if args.command == "shots":
            return _shots(args)
        return _publish(args) if args.command == "publish" else _host(args)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"Bloom: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
