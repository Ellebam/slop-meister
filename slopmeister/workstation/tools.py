"""Single catalog of daily workstation tools, read by the doctor and onboarding."""

from dataclasses import dataclass
from functools import cache
import os
from pathlib import Path
import shutil
import tomllib

from slopmeister import paths
from slopmeister.errors import SlopmeisterError
from slopmeister.workstation.host import Result

CATALOG = paths.ROOT / "src/workstation-tools.toml"
DIRECT_CHECKS = ("path", "codex", "docker", "python", "google-drive")
CHECKS = (*DIRECT_CHECKS, "external")
LOGIN_CHECKS = (
    "",
    "gh",
    "glab",
    "claude",
    "codex",
    "agy",
    "tailscale",
    "rclone",
    "opencode",
    "google-drive",
    "external:git:identity",
    "external:op:tokens",
)
ALLOWED_KEYS = frozenset(
    {
        "id",
        "binary",
        "check",
        "doctor_check",
        "required",
        "required_on",
        "platforms",
        "linux_root",
        "macos_app",
        "purpose",
        "feature_off",
        "install_macos",
        "install_linux",
        "login",
        "login_check",
        "doc",
        "commands",
        "private",
    }
)


@dataclass(frozen=True)
class ToolSpec:
    id: str
    binary: str
    check: str
    doctor_check: str
    required: bool
    required_on: tuple[str, ...]
    platforms: tuple[str, ...]
    linux_root: bool
    macos_app: str
    purpose: str
    feature_off: str
    install_macos: str
    install_linux: str
    login: str
    login_check: str
    doc: str
    commands: tuple[str, ...]
    private: bool

    def is_required(self, platform: str) -> bool:
        return self.required or platform in self.required_on

    def applies_to(self, platform: str) -> bool:
        return platform in self.platforms

    def install_for(self, platform: str) -> str:
        return self.install_macos if platform == "darwin" else self.install_linux


def _str(entry: dict, key: str, default: str = "") -> str:
    value = entry.get(key, default)
    if not isinstance(value, str):
        raise SlopmeisterError(f"workstation-tools.toml: {entry.get('id', '?')}.{key} must be str")
    return value.strip()


def _bool(entry: dict, key: str, default: bool = False) -> bool:
    value = entry.get(key, default)
    if not isinstance(value, bool):
        raise SlopmeisterError(f"workstation-tools.toml: {entry.get('id', '?')}.{key} must be bool")
    return value


def _str_list(entry: dict, key: str, default: tuple[str, ...] = ()) -> tuple[str, ...]:
    value = entry.get(key)
    if value is None:
        return default
    if not isinstance(value, list) or not all(isinstance(item, str) and item for item in value):
        raise SlopmeisterError(
            f"workstation-tools.toml: {entry.get('id', '?')}.{key} must be non-empty strings"
        )
    return tuple(value)


def _validate(spec: ToolSpec) -> ToolSpec:
    bad_keys = (
        not spec.id
        or spec.check not in CHECKS
        or spec.login_check not in LOGIN_CHECKS
        or not spec.purpose
        or not spec.install_macos
        or not spec.install_linux
        or not spec.doc
    )
    if bad_keys:
        raise SlopmeisterError(f"workstation-tools.toml: invalid entry {spec.id or '?'}")
    if not spec.platforms or any(p not in paths.PLATFORMS for p in spec.platforms):
        raise SlopmeisterError(f"workstation-tools.toml: invalid platforms for {spec.id}")
    if any(p not in spec.platforms for p in spec.required_on):
        raise SlopmeisterError(f"workstation-tools.toml: invalid required_on for {spec.id}")
    if spec.check == "external" and not spec.doctor_check:
        raise SlopmeisterError(f"workstation-tools.toml: {spec.id} needs doctor_check")
    if bool(spec.login_check) != bool(spec.login):
        raise SlopmeisterError(
            f"workstation-tools.toml: {spec.id} must pair login with login_check"
        )
    optional_somewhere = any(not spec.is_required(p) for p in spec.platforms)
    if optional_somewhere and not spec.feature_off:
        raise SlopmeisterError(f"workstation-tools.toml: optional {spec.id} needs feature_off")
    return spec


def _parse_entry(raw: object) -> ToolSpec:
    if not isinstance(raw, dict):
        raise SlopmeisterError("workstation-tools.toml: every [[tool]] must be a table")
    unknown = set(raw) - ALLOWED_KEYS
    if unknown:
        raise SlopmeisterError(
            f"workstation-tools.toml: unknown keys for {raw.get('id', '?')}: {sorted(unknown)}"
        )
    tool_id = _str(raw, "id")
    check = _str(raw, "check", "path")
    binary = _str(raw, "binary", tool_id if check in ("path", "codex", "docker") else "")
    return _validate(
        ToolSpec(
            id=tool_id,
            binary=binary,
            check=check,
            doctor_check=_str(raw, "doctor_check"),
            required=_bool(raw, "required", False),
            required_on=_str_list(raw, "required_on"),
            platforms=_str_list(raw, "platforms", paths.PLATFORMS),
            linux_root=_bool(raw, "linux_root", False),
            macos_app=_str(raw, "macos_app"),
            purpose=_str(raw, "purpose"),
            feature_off=_str(raw, "feature_off"),
            install_macos=_str(raw, "install_macos"),
            install_linux=_str(raw, "install_linux"),
            login=_str(raw, "login"),
            login_check=_str(raw, "login_check"),
            doc=_str(raw, "doc"),
            commands=_str_list(raw, "commands"),
            private=_bool(raw, "private", False),
        )
    )


@cache
def load(path: Path = CATALOG) -> tuple[ToolSpec, ...]:
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    entries = data.get("tool")
    if not isinstance(entries, list) or not entries:
        raise SlopmeisterError("workstation-tools.toml: expected non-empty [[tool]] list")
    specs = tuple(_parse_entry(entry) for entry in entries)
    seen: set[str] = set()
    for spec in specs:
        if spec.id in seen:
            raise SlopmeisterError(f"workstation-tools.toml: duplicate tool id {spec.id}")
        seen.add(spec.id)
    return specs


def by_id(name: str, path: Path = CATALOG) -> ToolSpec:
    for spec in load(path):
        if spec.id == name:
            return spec
    raise SlopmeisterError(f"workstation-tools.toml: unknown tool {name}")


def checked(platform: str, path: Path = CATALOG) -> tuple[ToolSpec, ...]:
    return tuple(
        spec for spec in load(path) if spec.applies_to(platform) and spec.check in DIRECT_CHECKS
    )


def login_tools(platform: str, path: Path = CATALOG) -> tuple[ToolSpec, ...]:
    return tuple(
        spec
        for spec in load(path)
        if spec.applies_to(platform)
        and spec.login_check
        and not spec.login_check.startswith("external:")
    )


def macos_app(path: str) -> str | None:
    candidate = Path(path)
    return str(candidate) if candidate.is_file() and os.access(candidate, os.X_OK) else None


def find_binary(spec: ToolSpec, platform: str) -> str | None:
    found = shutil.which(spec.binary)
    if found:
        return found
    if platform == "darwin" and spec.macos_app:
        return macos_app(spec.macos_app)
    return None


def install_fix(spec: ToolSpec, platform: str, needed: bool, system_install: str) -> str:
    if platform == "linux" and spec.linux_root:
        step = system_install
    else:
        cmd = spec.install_for(platform)
        step = cmd if spec.doc in cmd else f"{cmd}, see {spec.doc}"
    return step if needed else f"optional; {step}"


def missing_result(spec: ToolSpec, platform: str, needed: bool, system_install: str) -> Result:
    fix = install_fix(spec, platform, needed, system_install)
    if needed:
        return Result(f"tool:{spec.id}", "problem", "not on PATH", fix)
    return Result(f"tool:{spec.id}", "optional", f"not installed; off: {spec.feature_off}", fix)


def optional_login_skipped(spec: ToolSpec) -> Result:
    evidence = f"{spec.id} is not installed; off: {spec.feature_off}"
    fix = f"optional; install {spec.id}, then {spec.login}"
    return Result(f"login:{spec.id}", "optional", evidence, fix)
