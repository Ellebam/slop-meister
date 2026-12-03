"""Repository locations and the operator's environment. Nothing here names a field."""

from functools import cache
import os
from pathlib import Path
import re
import subprocess
import sys

from slopmeister.errors import SlopmeisterError
from slopmeister.session import git_environment

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
PLOTS = ROOT / "plots"
CODEX_BINARY = ".local/bin/codex"
ACCESS_PROFILES = ".config/slopmeister/access"
HOST_ALIAS = ".config/slopmeister/host"
VAULT_VARIABLE = "SLOPMEISTER_VAULT"
# One path on every machine, so no tracked file names where a machine's sync client puts the
# vault. On the Mac it is a link into the synced folder, whose path carries the account.
DEFAULT_VAULT = ".slopmeister/vault"
PLATFORM_VARIABLE = "SLOPMEISTER_PLATFORM"
PLATFORMS = ("darwin", "linux")


@cache
def main_checkout() -> Path:
    """The main checkout of this repository, so state written from a worktree outlives it."""
    argv = ["git", "-C", str(ROOT), "rev-parse", "--path-format=absolute", "--git-common-dir"]
    # A variable that redirects Git must not decide where this checkout keeps its state.
    env = git_environment.child()
    for name in git_environment.REDIRECTS:
        env.pop(name, None)
    try:
        result = subprocess.run(argv, capture_output=True, text=True, timeout=30, env=env)
    except OSError, subprocess.TimeoutExpired:
        return ROOT
    common = Path(result.stdout.strip())
    return common.parent if not result.returncode and common.name == ".git" else ROOT


def vault(home: Path | None = None) -> Path:
    """SLOPMEISTER_VAULT when set, otherwise the per-machine link below the home directory."""
    value = os.environ.get(VAULT_VARIABLE)
    return Path(value).expanduser() if value else (home or Path.home()) / DEFAULT_VAULT


def optional_vault(home: Path | None = None) -> Path | None:
    """The selected vault folder, or None where no variable is set and nothing is at the default.

    A set variable or a default entry that is no folder, such as a dangling link, names a vault
    the operator meant to have, so it stays an error instead of a session without knowledge."""
    path = vault(home)
    if path.is_dir():
        # Workers change directory and a link can be switched later, so pin the granted target.
        return path.resolve()
    try:
        path.lstat()
    except FileNotFoundError:
        if not os.environ.get(VAULT_VARIABLE):
            return None
    except OSError:
        # An entry that cannot be inspected, such as one behind a folder without search
        # permission, may be the operator's vault, so it must not read as no vault.
        pass
    raise SlopmeisterError(f"vault not found at {path}, set SLOPMEISTER_VAULT")


def vault_env(vault: Path | None) -> list[str]:
    """`env` arguments that give a later process this vault, or none."""
    return [f"{VAULT_VARIABLE}={vault}"] if vault else ["-u", VAULT_VARIABLE]


def platform() -> str:
    """This machine's system. A test names the other one, so both branches run in both gates."""
    name = os.environ.get(PLATFORM_VARIABLE) or sys.platform
    if name not in PLATFORMS:
        raise SlopmeisterError(f"unsupported system {name}, Slopmeister runs on macOS and Linux")
    return name


def host_alias(home: Path) -> str:
    """Read the local alias used by dispatchers and by plots/vault/bin/vault-commit.sh."""
    path = home / HOST_ALIAS
    label = b""
    try:
        if path.is_file():
            with path.open("rb") as stream:
                label = stream.read(34)
    except OSError:
        pass
    if not re.fullmatch(rb"[a-z0-9][a-z0-9-]{0,31}\n?", label):
        raise SlopmeisterError(f"missing or invalid machine alias in ~/{HOST_ALIAS}")
    return label.removesuffix(b"\n").decode("ascii")


def plot_declarations(default: Path = PLOTS) -> Path:
    return Path(os.environ.get("PLOT_DECLARATIONS") or default)


def session_root() -> Path:
    return Path(os.environ.get("PLOT_SESSION_ROOT") or Path.home() / ".slopmeister/sessions")


def codex_home() -> Path:
    return Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")


def _orca_selection(pointer: str) -> str:
    """The account home Orca's switcher names now, empty for System default."""
    path = Path(os.path.expanduser(pointer) if pointer.startswith("~/") else pointer)
    fix = "select an account or System default in Orca, then start again"
    try:
        selected = path.read_text().rstrip("\n")
    except FileNotFoundError:
        # Orca removes the file when it manages no account.
        return ""
    except (OSError, ValueError) as error:
        raise SlopmeisterError(
            f"cannot read Orca's Claude account selection {path}; {fix}"
        ) from error
    if not selected.isprintable():
        # A terminal would act on a control sequence in the name, also from an existing folder.
        raise SlopmeisterError(
            f"Orca's selected Claude account folder {ascii(selected)} has a non-printable "
            f"character in its name; {fix}"
        )
    if selected and not (os.path.isabs(selected) and os.path.isdir(selected)):
        raise SlopmeisterError(
            f"Orca's selected Claude account folder {selected} is not an existing directory; {fix}"
        )
    return selected


def orca_selection(home: Path) -> Path:
    """Where Orca names the account it starts its sessions with, also outside an Orca terminal."""
    name = "orca/claude-profiles/selected-host"
    if sys.platform == "darwin":
        return home / "Library/Application Support" / name
    return Path(os.environ.get("XDG_CONFIG_HOME") or home / ".config") / name


def claude_store(
    base: Path, *, switcher: bool = True, pointer: str | None = None
) -> tuple[Path | None, bool]:
    """The Claude store for a start in `base` now, and whether Orca's account switcher chose it.

    This is the rule of the `claude` function Orca defines in its terminals, which a launch line
    bypasses. A relative CLAUDE_CONFIG_DIR is relative to the directory the session runs in.
    `pointer` names Orca's selection file for a caller outside an Orca terminal.
    """
    value = os.environ.get("CLAUDE_CONFIG_DIR")
    if value == "":
        raise SlopmeisterError(
            "CLAUDE_CONFIG_DIR is empty, refusing to choose a Claude store; "
            "unset it or name a store"
        )
    pointer = os.environ.get("ORCA_CLAUDE_PROFILE_POINTER") or pointer
    user = os.environ.get("ORCA_CLAUDE_USER_CONFIG_DIR", "")
    operator_set = (
        value is not None
        and value != os.environ.get("ORCA_CLAUDE_INJECTED_CONFIG_DIR")
        and (not user or value.removesuffix("/") != user.removesuffix("/"))
    )
    if switcher and pointer and not operator_set:
        selected = _orca_selection(pointer)
        if selected:
            # Unchanged, because the exact text names the login's macOS Keychain entry.
            return Path(selected), True
        value = user if value and user else None
    return (None if value is None else Path(os.path.realpath(os.path.join(base, value)))), False
