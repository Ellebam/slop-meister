"""Install central global restrictions without reading client-saved Codex approvals.

agy's global settings also get the rendered allows, because Orca chats and bots start agy
with no settings flag, see docs/agy.md.
"""

import hashlib
import json
import os
from pathlib import Path
import tempfile

from slopmeister.agy.rules import agy_home_denies
from slopmeister.errors import SlopmeisterError
from slopmeister.paths import ROOT
from slopmeister.render.settings import codex_rules, memory_denies, permission_contract
from slopmeister.session import launch_identity

CLAUDE_LIVE = ".claude/settings.json"
CODEX_LIVE = ".codex/rules/permissions.rules"
AGY_LIVE = ".gemini/antigravity-cli/settings.json"
NAMES = (CLAUDE_LIVE, CODEX_LIVE, AGY_LIVE)
JSON_NAMES = (CLAUDE_LIVE, AGY_LIVE)
# agy 1.5 removes these keys from its settings file at start while they hold its default, false. The
# home install stores them the same way, so the next agy start leaves no drift.
AGY_OFF_DEFAULTS = ("enableTerminalSandbox", "useG1Credits")
# Exact agy denies an earlier render shipped and a later one dropped. The install only adds rules,
# so it removes these texts by name and keeps every other deny. Add a text when a render drops one.
RETIRED_AGY_DENIES = frozenset(
    (
        "command(gh api --method GET)",
        "command(gh api -X GET)",
        "command(glab api)",
        "command(glab api --method GET)",
        "command(glab api -X GET)",
        "command(op desktop)",
        "command(apply_patch)",
    )
)
# SHA-256 of every classifier text an earlier render or home template shipped. A home install drops
# these exact texts and keeps the operator's own rules. Add the old text's hash when one changes.
RETIRED_SOFT_RULES = frozenset(
    (
        "00a37959fc567f24bae21836f885c3e2dbc6fd6c11dc9a5fdeb85c5116d87551",
        "08731084f2bcd7686a4c22872c964eed898bdeb123e5cd25356df36a24bcf8ed",
        "0aa38cc694a23dafb609339895ce08921f5dd2272be5f61ae0ceb9ca105ca067",
        "1355eb88b2b4662cf7878b4601794430724e87628cd68efab5d4ab00a3dbcabf",
        "13eb4c1213531d18ad8de5bc7b663987b5731a9969b65ea9b8b971f806c12f83",
        "201d7987c433e3d75ae7ce9980a6bd5f00fc7a02c2e1e159174b4bb7bcca5cc8",
        "2d32566460a1e1cbba0fd81fb0bb44e7009e7aec99231aebc09610478e1d5971",
        "327d2a260951a5efd388800b52fa819f8046d84fc9188cac80e6e560c1933f15",
        "33ff74c83d707e22fb27e59a866a4fd96c32504dbca7fe8a2ecf604d9c11a9b0",
        "3b183ea7aec9538d123e76479e62448dcb4405222f385bd1a6931b838fbc9f1c",
        "424ff32433673ebb8c1939defa1ae952c3cd11586ccafda0969d4e388f76142d",
        "4e9cfdeb78252c5823a51b009a2e5a28a28aba6e0542cb2fc45dc25d13c246f1",
        "4f663be3d5f07ed750115184d829a242a9b627844f2db154b7b01f363aaf6bf8",
        "518101563978913bbd2cd59115d17a0a6d386c903098b1989f2597b73092c5d5",
        "5532a263adf902371f900131875a3f2a5034df54c0fa161df86fb5bc6f6a144b",
        "5aaec60ec86591e424c8336e58b435d458f3439c3a3a596dd50d95524c79ace5",
        "604819410b058987119f2ec5e343b73d4fea823dfbfd287b4b3f6a0556dd5f10",
        "6b48ff58534057872bbfe2f2730a3480fab7b94a984eaa160790da8b578acf9b",
        "70075052a18324246b6dd6b2caf335479f22949e4cc510059cc0f35337dad090",
        "70687a003fe733ead6aa6a388f6e71e8e7b6e525b36c54af12e8443a5e774864",
        "815598789417569f331bb87228f42858c2bffe91f8c136c0d32bfc7d39a91260",
        "818f5d334915ceab475b46a3a248da50db6f897f11e197881675253bb4c4330f",
        "886e66e30ab7270faea95929d9a27ef162c37cdcdfb70c884eb785c614b08267",
        "89da56fe101007c216ba4757610aa38e4dc377b1f318dfdd2be303bc7ce698a8",
        "8b061b250346cd56a491e052c946b730cc6cef10fa7e66dcd9a3abd305704518",
        "8cf20d18993cfa99d8286f3a4c909dab78652c69be2cc5fda81d5f841527dce2",
        "96e86e9f3f9a80aea28fae9759f65ca2d221e8d6547269e3b14332cc05775974",
        "9ea365efa4a04f348ed1e89f0455a2e0cbb1fd379cb8132e748122d683bf84a3",
        "a98554d320d45ef98a0d2d2e1e0af5eef5619b4cf11fc172f9b2ce6f1fda82ce",
        "aa1051d806f448263a22c5d9a4d2a590ce1fc44d70229b538bdefe72c9b1855c",
        "ba3ff02175a9289f6026abf45ceb7ca53c0a590ebbf0e34873ca99c27ff8376e",
        "bf449c0f9e90d39cda0a881c1d8bbe896c8a38b71787158227b9343083e04265",
        "c98e5a2a57931a4bda9fe5b03449d722f80e1c702676c7942f028a8b40a07b6f",
        "d4a1294023d45cffa744fbda091a6bea78bce543c0c900c1a49388be7a77d594",
        "d429bc3668a1fbd31fc5dca3becc6508efa51fa4c53b1a75f55787496f6dc423",
        "e2b248df55b901d1c97c7f1b2ee45ea15d3f0824be1f74bc8cd0f7028ea2ecab",
        "e49cd1a9a9a7751a5e4e03f481ef8b5e36236b373f413f5c17386491996d9379",
        "e55f643539c11d1e160e4709b1cd736260a606686e3f1bce67aaca0e5f09dde6",
        "e95ddbd42eff0d0e50f6d5b606abab2363af56085820812e6b3f48d0b17f92d7",
        "ed80f82b35c1a65e492dc896ca6d81ca7ae20f0c5eb6a98de8fa316679584d5e",
        "f7bd50ac88571d5ffdce768765e38eb980d45a833dffe5e25e7964f752378e8e",
    )
)


def _read(path: Path, *, limit: int | None = None) -> bytes | None:
    try:
        descriptor = launch_identity.open_nofollow(path, os.O_RDONLY | os.O_NONBLOCK)
    except FileNotFoundError:
        return None
    with os.fdopen(descriptor, "rb") as stream:
        if not launch_identity.regular_file(os.fstat(stream.fileno()), owned=True):
            raise ValueError("unsafe policy file")
        data = stream.read() if limit is None else stream.read(limit + 1)
        if limit is not None and len(data) > limit:
            raise ValueError("file exceeds read limit")
        return data


def _claude(original: bytes | None, root: Path) -> bytes:
    settings = json.loads(original) if original is not None else {}
    if not isinstance(settings, dict):
        raise ValueError("invalid settings object")
    home = json.loads((root / "plots/home/claude/settings.json.tmpl").read_bytes())
    settings["autoMemoryEnabled"] = home["autoMemoryEnabled"]
    wanted = json.loads((root / "dist/claude/settings.json").read_bytes())
    memory = memory_denies(permission_contract(root / "src/permissions.toml"))
    for section, key, value in (
        (
            "permissions",
            "deny",
            [r for r in wanted["permissions"]["deny"] if r.startswith("Bash(")] + memory,
        ),
        ("autoMode", "soft_deny", wanted["autoMode"]["soft_deny"]),
        # Install only removes retired lines here and leaves the operator's own entries.
        *(("autoMode", key, []) for key in ("environment", "allow")),
    ):
        current = settings.setdefault(section, {})
        if not isinstance(current, dict):
            raise ValueError("invalid settings section")
        if not value and key not in current:
            continue
        previous = current.get(key, [])
        if not isinstance(previous, list) or any(not isinstance(rule, str) for rule in previous):
            raise ValueError("invalid policy list")
        if section == "permissions":
            # Keep the operator's own deny rules, install cannot tell them from retired ones.
            value = [*previous, *(rule for rule in value if rule not in previous)]
        else:
            # A full opt-in omits the built-ins at home. Keep an existing marker until the
            # user explicitly removes it, and repair an incomplete opt-in like any other drift.
            if (
                key == "soft_deny"
                and settings["permissions"].get("defaultMode") == "bypassPermissions"
                and settings.get("skipDangerousModePermissionPrompt") is True
                and previous
            ):
                value = [rule for rule in value if rule != "$defaults"]
            value = _classifier_rules(previous, value)
        current[key] = value
    return (json.dumps(settings, indent=2, ensure_ascii=False) + "\n").encode()


def _agy(original: bytes | None, root: Path, home: Path) -> bytes:
    """Sets the rendered keys, removes each retired deny and adds each missing rendered rule. Every
    other key and rule stays, also an operator's own deny, which still wins over command(*)."""
    settings = json.loads(original) if original is not None else {}
    if not isinstance(settings, dict):
        raise ValueError("invalid settings object")
    wanted = json.loads((root / "dist/agy/settings.json").read_bytes())
    rendered = wanted.pop("permissions")
    rendered["deny"] += agy_home_denies(permission_contract(root / "src/permissions.toml"), home)
    settings.update(wanted)
    for key in AGY_OFF_DEFAULTS:
        if settings.get(key) is False:
            del settings[key]
    permissions = settings.setdefault("permissions", {})
    if not isinstance(permissions, dict):
        raise ValueError("invalid settings section")
    for key, value in rendered.items():
        previous = permissions.get(key, [])
        if not isinstance(previous, list) or any(not isinstance(rule, str) for rule in previous):
            raise ValueError("invalid policy list")
        if key == "deny":
            previous = [rule for rule in previous if rule not in RETIRED_AGY_DENIES]
        permissions[key] = [*previous, *(rule for rule in value if rule not in previous)]
    return (json.dumps(settings, indent=2, ensure_ascii=False) + "\n").encode()


def _classifier_rules(previous: list[str], wanted: list[str]) -> list[str]:
    kept = [r for r in previous if hashlib.sha256(r.encode()).hexdigest() not in RETIRED_SOFT_RULES]
    return [*kept, *(rule for rule in wanted if rule not in kept)]


def _expected(name: str, original: bytes | None, root: Path, home: Path) -> bytes:
    if name == CLAUDE_LIVE:
        return _claude(original, root)
    if name == AGY_LIVE:
        return _agy(original, root, home)
    contract = permission_contract(root / "src/permissions.toml")
    # Codex keeps the stricter layer and refuses a prompt rule in bypass mode, so a home prompt
    # would refuse what a session's own rules leave to the agent or its role.
    contract["command"] = [entry for entry in contract["command"] if entry["decision"] == "deny"]
    return codex_rules(contract).encode()


def status(home: Path, name: str, root: Path = ROOT) -> str:
    try:
        original = _read(home / name)
        if original is None:
            return "missing"
        expected = _expected(name, original, root, home)
        same = (
            json.loads(original) == json.loads(expected)
            if name in JSON_NAMES
            else original == expected
        )
        return "unchanged" if same else "differs"
    except OSError, ValueError, TypeError:
        return "differs"


def change(home: Path, name: str) -> str:
    return f"  {status(home, name)}: {name} central restrictions"


def validate(home: Path, names: set[str]) -> None:
    try:
        for name in names:
            _expected(name, _read(home / name), ROOT, home)
    except OSError, ValueError, TypeError:
        raise SlopmeisterError("Global policy is unreadable or unsafe; nothing written") from None


def _backup(backups: Path, name: str, original: bytes) -> None:
    backups.mkdir(parents=True, exist_ok=True, mode=0o700)
    backups.chmod(0o700)
    saved = backups / name
    saved.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    saved.parent.chmod(0o700)
    with os.fdopen(os.open(saved, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as stream:
        stream.write(original)
        stream.flush()
        os.fsync(stream.fileno())


def install(home: Path, backups: Path, name: str) -> None:
    path = home / name
    try:
        original = _read(path)
        updated = _expected(name, original, ROOT, home)
        if original is not None:
            _backup(backups, name, original)
        path.parent.mkdir(parents=True, exist_ok=True)
        descriptor, temporary = tempfile.mkstemp(dir=path.parent)
    except OSError, ValueError, TypeError:
        raise SlopmeisterError(f"Cannot prepare {name}; nothing replaced") from None
    try:
        with os.fdopen(descriptor, "wb") as stream:
            stream.write(updated)
            stream.flush()
            os.fsync(stream.fileno())
        if _read(path) != original:
            raise SlopmeisterError(f"{name} changed during install; nothing replaced")
        os.replace(temporary, path)
    except OSError, ValueError:
        raise SlopmeisterError(f"Cannot replace {name}; original kept") from None
    finally:
        Path(temporary).unlink(missing_ok=True)


def replace_json(
    home: Path, backups: Path, name: str, original: bytes | None, updated: dict
) -> None:
    """Write a merged hooks file with mode 0600 after a backup, unless it changed meanwhile."""
    destination = home / name
    if original is not None:
        _backup(backups, name, original)
    destination.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temporary = tempfile.mkstemp(dir=destination.parent)
    try:
        os.fchmod(descriptor, 0o600)
        with os.fdopen(descriptor, "w") as stream:
            json.dump(updated, stream, indent=2, ensure_ascii=False)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        if _read(destination) != original:
            raise SlopmeisterError(f"{name} changed during install; nothing replaced")
        os.replace(temporary, destination)
    except BaseException:
        Path(temporary).unlink(missing_ok=True)
        raise
