"""External bare-repository initialization and literal named-path commits."""

from collections.abc import Sequence
from functools import partial
import json
import math
import os
from pathlib import Path, PurePosixPath
import re
import signal
import stat
import subprocess
import sys
import tempfile
import time

from .environment import commit_environment, vault_path
from .environment import git_path as git_path
from .initialization import init_cli as init_cli

USAGE = 'usage: slopmeister-vault commit "one line message" -- <vault-relative path>...'
ADOPT_USAGE = "usage: slopmeister-vault adopt -- <vault-relative path>..."
PROBE_TIMEOUT = 30
ALIAS = re.compile(r"[a-z0-9][a-z0-9-]{0,31}")
# A head listing of the whole vault is a few hundred KB. A larger file is not one.
LISTING_MAX_BYTES = 16 * 1024 * 1024
# Most specific first, so a note keeps the reason of the listing that came closest.
LEFT_REASONS = ("changed after the listing", "different content", "not in listing", "no listing")


def _dataless(path: Path) -> bool:
    flag = getattr(stat, "SF_DATALESS", 0)
    return bool(flag and getattr(path.stat(), "st_flags", 0) & flag)


def note_bytes(path: str, vault: Path | None = None) -> tuple[Path, bytes]:
    """Read one contained regular note, never a placeholder whose bytes are not on this disk."""
    if path_problem(path):
        raise OSError("note path must be vault-relative without parent or control segments")
    root = (vault or vault_path()).resolve(strict=True)
    subject = root / path
    if subject.is_symlink():
        raise OSError("note path must not be a symlink")
    resolved = subject.resolve(strict=True)
    try:
        resolved.relative_to(root)
    except ValueError as error:
        raise OSError("note path resolves outside the vault") from error
    if not resolved.is_file():
        raise OSError("note path is not a regular file")
    if _dataless(resolved):
        raise OSError(
            "note is a dataless placeholder, the Drive mirror has not put its bytes on this "
            "disk, find ~/.slopmeister/vault/ -flags +dataless must print nothing"
        )
    return resolved, resolved.read_bytes()


def _split_commit(argv: Sequence[str]) -> tuple[list[str], list[str]] | None:
    if "--" not in argv:
        return None
    split = list(argv).index("--")
    return list(argv[:split]), list(argv[split + 1 :])


def path_problem(value: str) -> bool:
    path = PurePosixPath(value)
    return (
        not value
        or path.is_absolute()
        or not path.parts
        or ".." in value.split("/")
        or re.search(r"[\x00-\x1f\x7f]", value) is not None
    )


def _lock_command(command: Sequence[str], paths: Sequence[str]) -> tuple[list[str], dict[str, str]]:
    env = commit_environment()
    lock = Path(env["VAULT_LOCK"])
    if not lock.is_file() or not os.access(lock, os.X_OK):
        print(f"no vault lock helper at {lock}, run task home:install", file=sys.stderr)
        raise ValueError("vault lock helper is unavailable")
    launcher = env.get("SLOPMEISTER_VAULT_LAUNCHER")
    reentry = [launcher, *command] if launcher else [sys.argv[0], "vault", *command]
    command = [
        sys.executable,
        "-I",
        str(lock),
        "--git-dir",
        env["VAULT_GIT_DIR"],
        "--kind",
        "manual",
    ]
    for path in paths:
        command += ["--path", path]
    return [*command, "--", *reentry], env


def locked(command: Sequence[str], paths: Sequence[str]) -> int:
    try:
        argv, env = _lock_command(command, paths)
    except ValueError:
        return 1
    return _wait_holder(argv, env)


def _wait_holder(command: list[str], env: dict[str, str]) -> int:
    process = subprocess.Popen(command, env=env)
    previous = {
        sig: signal.signal(sig, lambda sig, _: process.send_signal(sig))
        for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)
    }
    try:
        process.wait()
        return process.returncode
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)


def _commit(wrapper: Path, words: list[str], paths: list[str]) -> int:
    env = commit_environment()
    vault = Path(env["SLOPMEISTER_VAULT"])
    named = ", ".join(paths)
    status = subprocess.run([str(wrapper), "add", "--", *paths], cwd=vault, env=env)
    if status.returncode:
        print(f"vault add failed; named paths remain dirty: {named}", file=sys.stderr)
        return 1
    unchanged = subprocess.run(
        [str(wrapper), "diff", "--cached", "--quiet", "--", *paths], cwd=vault, env=env
    )
    if unchanged.returncode == 0:
        print("nothing to commit under the named paths", file=sys.stderr)
        return 1
    committed = subprocess.run(
        [str(wrapper), "commit", "-q", "-m", " ".join(words), "--", *paths],
        cwd=vault,
        env=env,
    )
    if committed.returncode:
        print(f"vault commit failed; named paths remain dirty: {named}", file=sys.stderr)
        return 1
    _publish_head(wrapper, env)
    return subprocess.run(
        [str(wrapper), "show", "--stat", "--format=%h %s", "HEAD"], cwd=vault, env=env
    ).returncode


def host_alias() -> str | None:
    try:
        label = (Path.home() / ".config/slopmeister/host").read_text().removesuffix("\n")
    except OSError, UnicodeDecodeError:
        return None
    return label if ALIAS.fullmatch(label) else None


def backups_path(vault: Path) -> Path:
    """The synced folder next to the vault. A Mac's vault links into Drive, Linux mirrors it."""
    drive = vault.resolve().parent if vault.is_symlink() else Path.home() / "My Drive"
    return drive / "Backups"


def _publish_head(wrapper: Path, env: dict[str, str]) -> None:
    """Tell the other hosts which content this host committed, since only the files sync."""
    alias, backups = host_alias(), backups_path(vault_path())
    listed = subprocess.run(
        [str(wrapper), "ls-tree", "-r", "-z", "--full-tree", "HEAD"],
        cwd=env["SLOPMEISTER_VAULT"],
        env=env,
        capture_output=True,
        check=False,
        timeout=PROBE_TIMEOUT,
    )
    if alias is None or listed.returncode or not backups.parent.is_dir():
        print(
            f"warning: commit kept, head listing not written to {backups}, check the machine "
            "alias in ~/.config/slopmeister/host and the Drive folder",
            file=sys.stderr,
        )
        return
    blobs = {}
    for entry in listed.stdout.split(b"\0"):
        meta, _, name = entry.partition(b"\t")
        if meta.split()[1:2] == [b"blob"]:
            blobs[name.decode("utf-8", "surrogateescape")] = meta.split()[2].decode()
    listing = {"alias": alias, "committed": time.time(), "blobs": blobs}
    staged = None
    try:
        backups.mkdir(exist_ok=True)
        # A rename never lets the sync upload a half-written listing.
        handle, staged = tempfile.mkstemp(prefix=f".vault-head-{alias}.", dir=backups)
        with os.fdopen(handle, "w") as file:
            json.dump(listing, file)
        os.replace(staged, backups / f"vault-head-{alias}.json")
    except OSError as error:
        if staged:
            Path(staged).unlink(missing_ok=True)
        print(f"warning: commit kept, head listing not written: {error}", file=sys.stderr)


def _listings(backups: Path, own: str | None) -> list[dict]:
    """Other hosts' listings. A file that is not a well-formed listing counts as absent."""
    found = []
    for path in sorted(backups.glob("vault-head-*.json")):
        alias = path.name.removeprefix("vault-head-").removesuffix(".json")
        try:
            if alias == own or path.stat().st_size > LISTING_MAX_BYTES:
                continue
            listing = json.loads(path.read_bytes())
        except OSError, ValueError:
            continue
        if (
            isinstance(listing, dict)
            and listing.get("alias") == alias
            and ALIAS.fullmatch(alias)
            and isinstance(listing.get("committed"), (int, float))
            and math.isfinite(listing["committed"])
            and isinstance(listing.get("blobs"), dict)
        ):
            found.append(listing)
    return found


def _proof(path: str, wrapper: Path, env: dict[str, str], listings: list[dict]) -> str:
    """The alias whose listing proves the note, otherwise the reason it stays an open change."""
    probe = partial(subprocess.run, cwd=env["SLOPMEISTER_VAULT"], env=env, timeout=PROBE_TIMEOUT)
    # Adding the note would replace a version a session staged here and has not committed.
    if probe([str(wrapper), "diff", "--cached", "--quiet", "--", path]).returncode:
        return "left: staged change"
    try:
        resolved, data = note_bytes(path, Path(env["SLOPMEISTER_VAULT"]))
        modified = resolved.stat().st_mtime
        hashed = probe(
            [str(wrapper), "hash-object", "--stdin", "--path", path],
            input=data,
            capture_output=True,
            check=True,
        )
    except OSError, subprocess.CalledProcessError:
        return "left: unreadable"
    blob, reasons = hashed.stdout.decode().strip(), {LEFT_REASONS[-1]}
    for listing in listings:
        listed = listing["blobs"].get(path)
        if listed == blob and modified <= listing["committed"]:
            return listing["alias"]
        reasons.add(LEFT_REASONS[0 if listed == blob else 1 if listed else 2])
    return "left: " + next(reason for reason in LEFT_REASONS if reason in reasons)


def _adopt(wrapper: Path, paths: list[str]) -> int:
    env = commit_environment()
    listings = _listings(backups_path(vault_path()), host_alias())
    proofs = {path: _proof(path, wrapper, env, listings) for path in paths}
    proven = [path for path, proof in proofs.items() if not proof.startswith("left: ")]
    for path in paths:
        if path not in proven:
            print(f"left: {path} ({proofs[path].removeprefix('left: ')})")
    if proven:
        aliases = sorted({proofs[path] for path in proven})
        if _commit(wrapper, ["Adopt notes committed on", " and ".join(aliases)], proven):
            return 1
        for path in proven:
            print(f"adopted from {proofs[path]}: {path}")
    return 0 if len(proven) == len(paths) else 1


def _paths_problem(paths: list[str]) -> str | None:
    if not paths:
        return "explicit paths are required"
    if any(path_problem(path) for path in paths):
        return "paths must be vault-relative without root, parent or control segments"
    if any((vault_path() / path).is_dir() for path in paths):
        # These commands run unsandboxed and unprompted in every session, so a directory would
        # let one call commit notes another session is still writing.
        return "name each note, never a directory"
    return None


def _wrapper() -> Path | None:
    wrapper = Path(commit_environment()["VAULTGIT"])
    if wrapper.is_file() and os.access(wrapper, os.X_OK):
        return wrapper
    print(f"no vaultgit wrapper at {wrapper}, run task home:install", file=sys.stderr)
    return None


def commit_cli(argv: Sequence[str]) -> int:
    parts = _split_commit(argv)
    words, paths = parts if parts is not None else ([], [])
    problem = _paths_problem(paths) or (None if words else "a message is required")
    if problem:
        print(f"refused: {problem}, {USAGE}", file=sys.stderr)
        return 2
    wrapper = _wrapper()
    if wrapper is None:
        return 1
    if os.environ.get("SLOPMEISTER_VAULT_LOCKED") != "1":
        return locked(["commit", *argv], paths)
    return _commit(wrapper, words, paths)


def adopt_cli(argv: Sequence[str]) -> int:
    """Commit dirty notes whose exact content another host already committed by name."""
    paths = list(argv[1:]) if argv[:1] == ["--"] else []
    problem = _paths_problem(paths)
    if problem:
        print(f"refused: {problem}, {ADOPT_USAGE}", file=sys.stderr)
        return 2
    wrapper = _wrapper()
    if wrapper is None:
        return 1
    if os.environ.get("SLOPMEISTER_VAULT_LOCKED") != "1":
        return locked(["adopt", *argv], paths)
    return _adopt(wrapper, paths)
