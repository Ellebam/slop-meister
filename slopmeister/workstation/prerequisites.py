"""Per-machine prerequisites a fresh Mac misses, read from metadata, never a configured value."""

import json
import os
from pathlib import Path
import re
import shutil
import stat

from slopmeister import paths
from slopmeister.errors import SlopmeisterError
from slopmeister.session import (
    browser_state,
    launch_identity,
    secret_approval,
    secret_tier,
)
from slopmeister.session import context_meter as meter
from slopmeister.workstation import codex_config, codex_hooks, host, rules, tools
from slopmeister.workstation.host import Result

DEFAULT_HOME = Path.home()
BROWSER_PROFILES = ".local/state/slopmeister/browsers"
METER_FIX = (
    "optional for automatic compaction-count redispatch: "
    "install the Context Meter plugin in Orca, see docs/host-meter.md"
)
CODEX_HOOKS_FIX = "re-enable Slopmeister hooks in Codex /hooks"
BYPASS_MODE = "bypassPermissions"
CLAUDE_MODES = frozenset({"default", "acceptEdits", "plan", "auto", "dontAsk", BYPASS_MODE})
CLASSIFIER_KEYS = ("environment", "allow", "soft_deny")
CODEX_RULE = re.compile(r"(?m)^[ \t]*prefix_rule[ \t]*\(")

GIT_FIX = (
    "set user.name, user.email, user.signingkey and commit.gpgsign = true "
    "in the global Git configuration"
)
OP_FIX = (
    "ask the operator to run task op:setup and task op:approval, "
    "see docs/1password-setup.md#set-up-a-machine"
)
# An optional part nobody set up is no fault, as the doctor's vault row says.
NOT_SET_UP = "not set up, optional"
OP_FILES = (*(f"{tier}.token" for tier in secret_tier.TIERS), secret_tier.LISTS)
CHROME_FIX = "install Google Chrome, see docs/agent-hosts.md#browser-prerequisites"
PAGE_TOOL_FIX = "run task browser:install"
PROFILE_FIX = "open the first one, see docs/agent-hosts.md#open-the-first-agent-browser"
POWER_FIX = "ask the operator to run sudo pmset -c sleep 0, see docs/phone-access.md"


def _git(key: str) -> tuple[int | None, str]:
    return host.run("git", "config", "--global", "--get", key)


def git_identity() -> Result:
    found = {key: _git(key) for key in ("user.name", "user.email")}
    if any(code is None for code, _ in found.values()):
        return Result("git:identity", "unknown", "git config could not run", GIT_FIX)
    # Git refuses to commit with an empty name or address, so an empty value counts as unset.
    missing = [key for key, (code, value) in found.items() if code != 0 or not value]
    if missing:
        return Result("git:identity", "problem", "unset: " + ", ".join(missing), GIT_FIX)
    return Result("git:identity", "ok", "user.name and user.email are set", "none")


def _fingerprint(path: Path) -> str | None:
    """ssh-keygen reads the key, so this process opens no key file and keeps no key text."""
    code, output = host.run("ssh-keygen", "-l", "-f", str(path))
    fields = output.split()
    return fields[1] if code == 0 and len(fields) > 1 else None


def _ssh_signer(key: str, home: Path) -> tuple[str, str]:
    """The vault note keeps each private key beside its .pub, an agent-held key also signs."""
    if key.startswith("key::"):
        code, listed = host.run("ssh-add", "-L")
        held = {tuple(line.split()[:2]) for line in listed.splitlines()} if code == 0 else set()
        wanted = tuple(key[5:].split()[:2]) in held
        evidence = f"{'an' if wanted else 'no'} SSH agent key signs for user.signingkey"
        return ("ok" if wanted else "problem"), evidence
    public = Path(key).expanduser()
    private = public.with_suffix("") if public.suffix == ".pub" else public
    tokens = (home / secret_tier.DIRECTORY).resolve()
    if any(
        tokens == real or tokens in real.parents for real in (public.resolve(), private.resolve())
    ):
        return "problem", f"user.signingkey points into ~/{secret_tier.DIRECTORY}"
    wanted = _fingerprint(public)
    if wanted is None:
        return "problem", "user.signingkey names no readable SSH key"
    code, listed = host.run("ssh-add", "-l")
    agent = code == 0 and wanted in {line.split()[1] for line in listed.splitlines() if " " in line}
    # ssh-keygen ignores a private key that others can read, and Git then cannot sign.
    closed = private.is_file() and not stat.S_IMODE(private.stat().st_mode) & 0o077
    held = agent or (closed and (private == public or _fingerprint(private) == wanted))
    evidence = f"{'a' if held else 'no'} private SSH key signs for user.signingkey"
    return ("ok" if held else "problem"), evidence


def _signer(form: str, key: str, home: Path) -> tuple[str, str]:
    if form == "ssh":
        return _ssh_signer(key, home)
    if form != "openpgp":
        return "unknown", "gpg.format is neither openpgp nor ssh"
    code, _ = host.run("gpg", "--list-secret-keys", key)
    if code is None:
        return "unknown", "gpg could not run"
    held = code == 0
    evidence = f"gpg holds {'the' if held else 'no'} secret key for user.signingkey"
    return ("ok" if held else "problem"), evidence


def _signing(home: Path) -> tuple[str, str]:
    sign, key, form = (_git(key) for key in ("commit.gpgsign", "user.signingkey", "gpg.format"))
    if None in (sign[0], key[0], form[0]):
        return "unknown", "git config could not run"
    if sign != (0, "true"):
        return "problem", "commit.gpgsign is not true"
    if key[0] != 0 or not key[1]:
        return "problem", "user.signingkey is unset"
    return _signer(form[1] if form[0] == 0 else "openpgp", key[1], home)


def git_signing(home: Path) -> Result:
    """Unsigned commits fail on the repositories that require signing, so a key must sign."""
    # Git exits 1 for an unset key, so neither setting means nobody chose signing.
    if _git("commit.gpgsign") != (0, "true") and _git("user.signingkey")[0] == 1:
        return Result("git:signing", "ok", f"commit signing {NOT_SET_UP}", "none")
    status, evidence = _signing(home)
    return Result("git:signing", status, evidence, "none" if status == "ok" else GIT_FIX)


def _private(path: Path) -> bool:
    """The broker's own checks that metadata can answer, the file itself is never opened."""
    try:
        info = path.lstat()
    except FileNotFoundError:
        return False
    return (
        launch_identity.regular_file(info, owned=True)
        and info.st_nlink == 1
        and stat.S_IMODE(info.st_mode) == 0o600
        and 0 < info.st_size <= secret_tier.FILE_LIMIT
    )


def _owner_only(info: os.stat_result) -> bool:
    return (
        stat.S_ISDIR(info.st_mode)
        and info.st_uid == os.getuid()
        and stat.S_IMODE(info.st_mode) == 0o700
    )


def op_tokens(home: Path) -> Result:
    folder = home / secret_tier.DIRECTORY
    try:
        info = folder.lstat()
    except FileNotFoundError:
        evidence = f"no folder ~/{secret_tier.DIRECTORY}, {NOT_SET_UP}"
        return Result("op:tokens", "ok", evidence, "none")
    if not _owner_only(info):
        evidence = f"~/{secret_tier.DIRECTORY} is not a private folder with mode 700"
        return Result("op:tokens", "problem", evidence, OP_FIX)
    bad = [name for name in (*OP_FILES, secret_approval.SETTINGS) if not _private(folder / name)]
    if bad:
        evidence = "missing, empty or not private: " + ", ".join(bad)
        return Result("op:tokens", "problem", evidence, OP_FIX)
    return Result("op:tokens", "ok", "every token and setting file is private", "none")


def _profile_folders(profiles: Path) -> list[Path]:
    """Only names `start` accepts, so a renamed backup or a stray file is no profile."""
    named = browser_state.PROFILE_NAME.fullmatch
    return [
        folder
        for folder in sorted(profiles.glob("*"))
        if named(folder.name) and (folder.is_symlink() or folder.is_dir())
    ]


def _profile_gap(profiles: Path) -> tuple[str, str] | None:
    """What keeps agents from every profile, with the fix, or None when one profile is ready."""
    if profiles.is_symlink() or (profiles.is_dir() and not _owner_only(profiles.lstat())):
        exposed = [profiles]
    else:
        folders = _profile_folders(profiles)
        # A failed start leaves the folder behind, Chrome itself writes `Local State`.
        exposed = [folder for folder in folders if not _owner_only(folder.lstat())]
        if any((folder / "Local State").is_file() for folder in folders if folder not in exposed):
            return None
    if exposed:
        # `start` refuses such a folder, so opening a browser would not repair it.
        folder = exposed[0]
        repair = "replace it if it is a link, and run chmod 700 on it"
        return (
            f"{folder} is not an owner-only folder",
            f"ask the operator to check {folder}, {repair}",
        )
    return f"no profile that Chrome has opened in {profiles}", PROFILE_FIX


def _profiles_dir(home: Path | None) -> Path:
    profiles = browser_state.PROFILES
    if home is None or home == DEFAULT_HOME:
        return profiles
    if profiles == DEFAULT_HOME / BROWSER_PROFILES:
        return home / BROWSER_PROFILES
    return profiles


def agent_browser(home: Path | None = None) -> Result:
    chrome, profiles = browser_state.CHROME[paths.platform()], _profiles_dir(home)
    try:
        entry = browser_state.data_home() / browser_state.PAGE_CLI
    except ValueError, OSError:
        return Result(
            "agent-browser",
            "problem",
            f"linked or invalid browser data folder {browser_state.data_directory()}",
            "set XDG_DATA_HOME to an absolute folder without links for agents and "
            "run task browser:install with that setting",
        )
    if not entry.is_file() and not profiles.is_symlink() and not _profile_folders(profiles):
        spec = tools.by_id("agent-browser")
        fix = f"optional; {spec.install_for(paths.platform())}, see {spec.doc}"
        return Result("agent-browser", "optional", f"not set up; off: {spec.feature_off}", fix)
    gaps = []
    if not chrome.is_file():
        gaps.append((f"no Google Chrome at {chrome}", CHROME_FIX))
    if not entry.is_file():
        gaps.append((f"no page tool at {entry}", PAGE_TOOL_FIX))
    if gap := _profile_gap(profiles):
        gaps.append(gap)
    if gaps:
        evidence, fix = ("; ".join(part) for part in zip(*gaps, strict=True))
        return Result("agent-browser", "problem", evidence, fix)
    return Result("agent-browser", "ok", "Chrome, the page tool and a profile are ready", "none")


def _str_list(value: object) -> list[str]:
    if value is None:
        return []
    if not (isinstance(value, list) and all(isinstance(item, str) for item in value)):
        raise ValueError("malformed list")
    return value


def _claude_classifier(mode_label: str, auto_mode: object) -> str:
    if mode_label == BYPASS_MODE:
        return "off (bypass)"
    if auto_mode is None:
        return "unset"
    if not isinstance(auto_mode, dict):
        raise ValueError("malformed autoMode")
    lists = {key: _str_list(auto_mode.get(key)) for key in CLASSIFIER_KEYS}
    has_defaults = any("$defaults" in values for values in lists.values())
    state = "defaults-on" if has_defaults else "defaults-off"
    return f"{state} ({len(lists['soft_deny'])} soft_deny)"


def _parse_claude_permissions(raw: bytes) -> tuple[str, bool]:
    data = json.loads(raw)
    if not isinstance(data, dict):
        raise ValueError("not an object")
    perms = data.get("permissions")
    if perms is not None and not isinstance(perms, dict):
        raise ValueError("malformed permissions")
    perms_dict = perms or {}
    mode = perms_dict.get("defaultMode")
    if mode is not None and not (isinstance(mode, str) and mode in CLAUDE_MODES):
        return "claude: mode=unrecognized", True
    mode_label = "default" if mode is None else mode
    denies = _str_list(perms_dict.get("deny"))
    classifier = _claude_classifier(mode_label, data.get("autoMode"))
    return f"claude: mode={mode_label}, denies={len(denies)}, classifier={classifier}", False


def _claude_permissions(home: Path) -> tuple[str, bool]:
    try:
        raw = rules._read(home / rules.CLAUDE_LIVE)
        return ("claude: missing", True) if raw is None else _parse_claude_permissions(raw)
    except OSError, ValueError:
        return "claude: unreadable", True


def _codex_trust(home: Path) -> str:
    hooks_state = codex_hooks.status(home)
    if hooks_state != "unchanged":
        return hooks_state
    try:
        live = codex_config._live(home / codex_config.NAME)
        return "missing" if live is None else codex_config._trust(live, home)
    except OSError, ValueError, SlopmeisterError:
        return "unreadable"


def _codex_permissions(home: Path) -> tuple[str, str, str]:
    unknown = False
    try:
        raw_rules = rules._read(home / rules.CODEX_LIVE)
        if raw_rules is None:
            rules_label, unknown = "missing", True
        else:
            rules_label = f"{len(CODEX_RULE.findall(raw_rules.decode()))} rules"
    except OSError, ValueError:
        rules_label, unknown = "unreadable", True
    trust = _codex_trust(home)
    note = f"codex: {rules_label}, hooks={trust}"
    if trust == "disabled":
        return note, "problem", CODEX_HOOKS_FIX
    if trust in ("untrusted", "differs", "unsafe"):
        return note, "problem", host.INSTALL
    if unknown or trust in ("missing", "unreadable"):
        return note, "unknown", host.INSTALL
    return note, "ok", "none"


def session_permissions(home: Path) -> Result:
    """Effective Claude and Codex permission state without exposing private rule text."""
    claude_note, claude_unknown = _claude_permissions(home)
    codex_note, codex_status, codex_fix = _codex_permissions(home)
    evidence = f"{claude_note}; {codex_note}"
    if codex_status == "problem":
        return Result("session-permissions", "problem", evidence, codex_fix)
    if claude_unknown or codex_status == "unknown":
        return Result("session-permissions", "unknown", evidence, host.INSTALL)
    return Result("session-permissions", "ok", evidence, "none")


def context_meter(home: Path) -> Result:
    if found := meter.reader(home):
        folder = found.parents[2].relative_to(home)
        if shutil.which("node") is None:
            spec = tools.by_id("node")
            evidence = (
                f"reader under ~/{folder}, but node is not on PATH; "
                "automatic compaction-count redispatch is off, manual --redispatch works"
            )
            fix = f"{spec.install_for(paths.platform())}, see {spec.doc}"
            return Result("context-meter", "problem", evidence, fix)
        evidence = f"reader under ~/{folder}; automatic compaction-count redispatch available"
        return Result("context-meter", "ok", evidence, "none")
    installed = any(os.path.lexists(home / folder / meter.PLUGIN) for folder in meter.FOLDERS)
    if not installed:
        spec = tools.by_id("context-meter")
        fix = f"optional; {spec.install_for(paths.platform())}, see {spec.doc}"
        evidence = f"not installed; off: {spec.feature_off}; manual --redispatch works"
        return Result("context-meter", "optional", evidence, fix)
    evidence = (
        f"no {meter.PLUGIN} reader; automatic compaction-count redispatch is off, "
        "manual --redispatch works"
    )
    return Result("context-meter", "problem", evidence, METER_FIX)


def power_sleep() -> Result:
    """A sleeping Mac drops the phone route and every running worker."""
    code, output = host.run("pmset", "-g", "custom")
    if code != 0:
        return Result("power:sleep", "unknown", output or f"pmset exited {code}", POWER_FIX)
    section, value = "", None
    for line in output.splitlines():
        if not line.startswith(" "):
            section = line.strip()
        elif section == "AC Power:" and line.split()[:1] == ["sleep"]:
            value = line.split()[1]
    if value is None:
        return Result("power:sleep", "unknown", "no sleep value for AC Power", POWER_FIX)
    status = "ok" if value == "0" else "problem"
    return Result("power:sleep", status, f"sleep {value} on AC Power", POWER_FIX)


def rows(home: Path) -> list[Result]:
    found = [
        git_identity(),
        git_signing(home),
        op_tokens(home),
        agent_browser(home),
        session_permissions(home),
        context_meter(home),
    ]
    if paths.platform() == "darwin":
        found.append(power_sleep())
    return found
