"""Repository locations and the operator's environment. Nothing here names a field."""

from collections.abc import Mapping
from functools import cache
import os
from pathlib import Path
import re
import stat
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
# The same for this repository, which may live in any folder. `task home:install` sets the link.
CHECKOUT = ".slopmeister/checkout"
PLATFORM_VARIABLE = "SLOPMEISTER_PLATFORM"
PLATFORMS = ("darwin", "linux")
CLAUDE_SELECTION = "orca/claude-profiles/selected-host"
CLAUDE_INJECTED = "ORCA_CLAUDE_INJECTED_CONFIG_DIR"
CLAUDE_ACCOUNT_KEYS = ("CLAUDE_CONFIG_DIR", CLAUDE_INJECTED)
# One absolute folder path fits many times over.
SELECTION_BYTES = 4096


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


def claude_selection(home: Path, env: Mapping[str, str] | None = None) -> Path:
    """The file in which Orca's account switcher names the selected account on this host."""
    env = os.environ if env is None else env
    if platform() == "darwin":
        return home / "Library/Application Support" / CLAUDE_SELECTION
    return Path(env.get("XDG_CONFIG_HOME") or home / ".config") / CLAUDE_SELECTION


def _read_selection(path: Path) -> str:
    # Every Claude start reads this file before any child timeout applies, so a named pipe or a
    # huge file must not block or fill memory.
    descriptor = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOCTTY)
    try:
        if not stat.S_ISREG(os.fstat(descriptor).st_mode):
            raise OSError("not a regular file")
        data = os.read(descriptor, SELECTION_BYTES + 1)
    finally:
        os.close(descriptor)
    if len(data) > SELECTION_BYTES:
        raise ValueError(f"longer than {SELECTION_BYTES} bytes")
    return data.decode()


def claude_pointer(env: Mapping[str, str]) -> Path:
    """The file a start from `env` reads Orca's selection from, the override or the host's."""
    home = Path(env.get("HOME") or Path.home())
    pointer = env.get("ORCA_CLAUDE_PROFILE_POINTER")
    if not pointer:
        return claude_selection(home, env)
    # Orca writes `~/` for the home of the environment the start comes from.
    return home / pointer[2:] if pointer.startswith("~/") else Path(pointer)


def _orca_selection(path: Path) -> str:
    """The account home Orca's switcher names now, empty for System default."""
    fix = "select an account or System default in Orca, then start again"
    try:
        selected = _read_selection(path).rstrip("\n")
    except FileNotFoundError:
        # Orca removes the file when it manages no account.
        return ""
    except (OSError, ValueError) as error:
        raise SlopmeisterError(
            f"cannot read Orca's Claude account selection {path}: {error}; {fix}"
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


def claude_store(
    base: Path, *, switcher: bool = True, env: Mapping[str, str] | None = None
) -> tuple[Path | None, bool]:
    """The Claude store for a start in `base` now, and whether Orca's account switcher chose it.

    This is the rule of the `claude` function Orca defines in its terminals, which a launch line
    bypasses. A relative CLAUDE_CONFIG_DIR is relative to the directory the session runs in.
    ORCA_CLAUDE_PROFILE_POINTER overrides where Orca's selection is read, otherwise every start
    reads the host's selection file, also outside an Orca terminal. `env` is the environment the
    start comes from, the current one by default.
    """
    env = os.environ if env is None else env
    value = env.get("CLAUDE_CONFIG_DIR")
    if value == "":
        raise SlopmeisterError(
            "CLAUDE_CONFIG_DIR is empty, refusing to choose a Claude store; "
            "unset it or name a store"
        )
    user = env.get("ORCA_CLAUDE_USER_CONFIG_DIR", "")
    operator_set = (
        value is not None
        and value != env.get(CLAUDE_INJECTED)
        and (not user or value.removesuffix("/") != user.removesuffix("/"))
    )
    if switcher and not operator_set:
        selected = _orca_selection(claude_pointer(env))
        if selected:
            # Unchanged, because the exact text names the login's macOS Keychain entry.
            return Path(selected), True
        value = user if value and user else None
    return (None if value is None else Path(os.path.realpath(os.path.join(base, value)))), False


def claude_env(
    base: Path, env: Mapping[str, str] | None = None, *, switcher: bool = True
) -> dict[str, str]:
    """A copy of `env` whose account keys start Claude in `base` on the store claude_store chose.

    Orca's injected mark goes only with a store the switcher chose, so a later start inside the
    child reads the selection again, and an operator's own store stays the operator's.
    """
    child = dict(os.environ if env is None else env)
    root, switched = claude_store(base, switcher=switcher, env=child)
    child.pop(CLAUDE_INJECTED, None)
    child.pop("CLAUDE_CONFIG_DIR", None)
    if root is not None:
        child["CLAUDE_CONFIG_DIR"] = str(root)
    if switched:
        child[CLAUDE_INJECTED] = str(root)
    return child
