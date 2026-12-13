"""Read-only tool and login probes for optional and multi-step workstation features."""

import json
import os
from pathlib import Path

from slopmeister import paths
from slopmeister.opencode import native as opencode_native
from slopmeister.workstation import host, tools
from slopmeister.workstation.host import Result

TAILSCALE_OFF_STATES = frozenset({"NeedsLogin", "NeedsMachineAuth", "Stopped", "NoState"})


def _docker_compose(path: str, spec: tools.ToolSpec) -> Result:
    fix = f"optional; install the Docker Compose plugin, see {spec.doc}"
    code, output = host.run(path, "compose", "version")
    if code is None:
        return Result(f"tool:{spec.id}", "unknown", output, fix)
    if code == 0:
        return Result(f"tool:{spec.id}", "ok", f"{path} (daemon and compose ready)", "none")
    evidence = (
        f"{path} daemon running, docker compose unavailable (exit {code}); off: {spec.feature_off}"
    )
    return Result(f"tool:{spec.id}", "optional", evidence, fix)


def docker_tool(spec: tools.ToolSpec, platform: str, system_install: str) -> Result:
    needed = spec.is_required(platform)
    path = tools.find_binary(spec, platform)
    if not path:
        return tools.missing_result(spec, platform, needed, system_install)
    fix = f"optional; start Docker, see {spec.doc}"
    code, output = host.run(path, "info")
    if code is None:
        return Result(f"tool:{spec.id}", "unknown", output, fix)
    if code != 0:
        evidence = f"{path} installed, daemon not running (exit {code}); off: {spec.feature_off}"
        return Result(f"tool:{spec.id}", "optional", evidence, fix)
    return _docker_compose(path, spec)


def _drive_folders(home: Path) -> list[Path]:
    cloud = home / "Library/CloudStorage"
    return sorted(p for p in cloud.glob("GoogleDrive-*") if p.is_dir()) if cloud.is_dir() else []


def google_drive_tool(spec: tools.ToolSpec, home: Path, system_install: str) -> Result:
    app = tools.macos_app(spec.macos_app) if spec.macos_app else None
    if app:
        return Result(f"tool:{spec.id}", "ok", app, "none")
    if _drive_folders(home):
        return Result(f"tool:{spec.id}", "ok", "Google Drive mirror folder is present", "none")
    return tools.missing_result(spec, "darwin", False, system_install)


def google_drive_login(spec: tools.ToolSpec, home: Path) -> Result:
    if _drive_folders(home):
        evidence = "Google Drive mirror folder is present; confirm sign-in in Drive if sync pauses"
        return Result(f"login:{spec.id}", "ok", evidence, "none")
    evidence = f"no Google Drive mirror folder; off: {spec.feature_off}"
    return Result(f"login:{spec.id}", "optional", evidence, f"optional; {spec.login}")


def agy_login() -> Result:
    """The exit code only, so no account name or token enters the report."""
    spec = tools.by_id("agy")
    binary = tools.find_binary(spec, paths.platform())
    if binary is None:
        return tools.optional_login_skipped(spec)
    code, output = host.run(binary, "login", "--status")
    if code is None:
        return Result("login:agy", "unknown", output, f"optional; {spec.login}")
    if code == 0:
        return Result("login:agy", "ok", "agy login --status exited 0", "none")
    evidence = f"agy login --status exited {code}; off: {spec.feature_off}"
    return Result("login:agy", "optional", evidence, f"optional; {spec.login}")


def _tailscale_backend(spec: tools.ToolSpec, code: int, output: str) -> Result:
    fix = f"optional; {spec.login}"
    try:
        backend = json.loads(output).get("BackendState")
    except ValueError, AttributeError:
        backend = None
    if not isinstance(backend, str) or not backend.isalnum() or len(backend) > 32:
        status = "optional" if code != 0 else "unknown"
        evidence = (
            f"tailscale status exited {code}; off: {spec.feature_off}"
            if code != 0
            else "no BackendState answer from tailscale status"
        )
        return Result("login:tailscale", status, evidence, fix)
    if backend == "Running" and code == 0:
        return Result("login:tailscale", "ok", "BackendState=Running", "none")
    if backend in TAILSCALE_OFF_STATES:
        return Result(
            "login:tailscale", "optional", f"BackendState={backend}; off: {spec.feature_off}", fix
        )
    return Result("login:tailscale", "unknown", f"BackendState={backend}", fix)


def tailscale_login() -> Result:
    """Only BackendState from tailscale status --json, never hostnames, IPs or users."""
    spec = tools.by_id("tailscale")
    binary = tools.find_binary(spec, paths.platform())
    if binary is None:
        return tools.optional_login_skipped(spec)
    code, output = host.run(binary, "status", "--json")
    if code is None:
        return Result("login:tailscale", "unknown", output, f"optional; {spec.login}")
    return _tailscale_backend(spec, code, output)


def _rclone_remote_ready(output: str, needed: bool) -> bool:
    remotes = {line.strip() for line in output.splitlines() if line.strip().endswith(":")}
    if not needed:
        return bool(remotes)
    wanted = os.environ.get("DRIVE_SYNC_REMOTE", "drive:").split(":", 1)[0].strip() + ":"
    return wanted in remotes


def rclone_login(*, needed: bool | None = None) -> Result:
    """Local rclone config only, never network access and never prints remote names."""
    spec = tools.by_id("rclone")
    platform = paths.platform()
    required = spec.is_required(platform) if needed is None else needed
    binary = tools.find_binary(spec, platform)
    if binary is None:
        return (
            Result("login:rclone", "unknown", "rclone is not installed", spec.login)
            if required
            else tools.optional_login_skipped(spec)
        )
    code, output = host.run(binary, "listremotes")
    if code is None:
        return Result("login:rclone", "unknown", output, spec.login)
    if code == 0 and _rclone_remote_ready(output, required):
        return Result("login:rclone", "ok", "rclone has a configured remote", "none")
    missing = "configured Drive sync remote missing" if required else "no rclone remote configured"
    return (
        Result("login:rclone", "problem", missing, spec.login)
        if required
        else Result(
            "login:rclone",
            "optional",
            f"{missing}; off: {spec.feature_off}",
            f"optional; {spec.login}",
        )
    )


def opencode_login(home: Path) -> Result:
    """Reuse OpenCode's config and provider check without exposing any secret values."""
    spec = tools.by_id("opencode")
    if tools.find_binary(spec, paths.platform()) is None:
        return tools.optional_login_skipped(spec)
    env = {**os.environ, "HOME": str(home)}
    if "XDG_CONFIG_HOME" not in os.environ:
        env["XDG_CONFIG_HOME"] = str(home / ".config")
    configs = opencode_native._config_files(env)
    if not any(path.is_file() for path in configs):
        evidence = f"OpenCode not configured; off: {spec.feature_off}"
        return Result("login:opencode", "optional", evidence, f"optional; {spec.login}")
    try:
        opencode_native.require_provider(env)
    except opencode_native.Blocked:
        evidence = f"OpenCode provider key reference missing; off: {spec.feature_off}"
        return Result("login:opencode", "optional", evidence, f"optional; {spec.login}")
    return Result(
        "login:opencode", "ok", "OpenCode configuration and provider references ready", "none"
    )
