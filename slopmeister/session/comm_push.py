"""Fail-closed push-gate workspace verification helpers (local and paired SSH).

Split from comm_bot.py to stay under the module line budget while keeping trusted verification
isolated from untrusted worker checkouts.
"""

import os
from pathlib import Path
import re
import subprocess

from slopmeister.session import comm_wire, remote_ssh

SHA = re.compile(r"[0-9a-fA-F]{7,40}")
GIT_REF = re.compile(r"[A-Za-z0-9_./-]{1,128}")
CHECK_TIMEOUT = 45
SKIPPED_SCAN_MARKER = "private identifiers not checked"
TRUSTED_BIN_REL = Path(".slopmeister/checkout/bin/slopmeister")
DEFAULT_PATTERNS_REL = Path(".config/slopmeister/private-patterns")


def validate_git_refs(head: str, base: str | None) -> None:
    if not SHA.fullmatch(head):
        raise comm_wire.CommError("--head must be a 7-40 character hex commit SHA")
    bad_base = base and (base.startswith("-") or ".." in base or not GIT_REF.fullmatch(base))
    if bad_base:
        raise comm_wire.CommError("invalid --base ref or commit")


def _trusted_local_verifier() -> Path | None:
    home_bin = Path.home() / TRUSTED_BIN_REL
    if home_bin.is_file() and os.access(home_bin, os.X_OK):
        return home_bin
    repo_bin = Path(__file__).resolve().parents[2] / "bin/slopmeister"
    if repo_bin.is_file() and os.access(repo_bin, os.X_OK):
        return repo_bin
    return None


def _run_local_leak_scan(workspace: str) -> bool:
    verifier = _trusted_local_verifier()
    if verifier is None:
        return False
    patterns = os.environ.get("SLOPMEISTER_PRIVATE_PATTERNS") or str(
        Path.home() / DEFAULT_PATTERNS_REL
    )
    env = dict(os.environ, SLOPMEISTER_PRIVATE_PATTERNS=patterns)
    try:
        proc = subprocess.run(
            [str(verifier), "quality", "--root", workspace],
            env=env,
            capture_output=True,
            text=True,
            timeout=CHECK_TIMEOUT,
            check=False,
        )
    except OSError, subprocess.TimeoutExpired:
        return False
    combined = (proc.stdout or "") + "\n" + (proc.stderr or "")
    return proc.returncode == 0 and SKIPPED_SCAN_MARKER not in combined


def _run_local_git(workspace: str, *git_args: str) -> subprocess.CompletedProcess[str] | None:
    try:
        return subprocess.run(
            ["git", "-C", workspace, *git_args],
            capture_output=True,
            text=True,
            timeout=CHECK_TIMEOUT,
            check=False,
        )
    except OSError, subprocess.TimeoutExpired:
        return None


def _verify_local(workspace: str, head: str, base: str | None, check_leak: bool) -> dict[str, bool]:
    head_proc = _run_local_git(workspace, "rev-parse", "HEAD")
    actual = head_proc.stdout.strip().lower() if head_proc and head_proc.returncode == 0 else ""
    status_proc = _run_local_git(workspace, "status", "--porcelain", "--untracked-files=no")
    clean = bool(status_proc and status_proc.returncode == 0 and status_proc.stdout == "")
    checks = {
        "head_match": bool(actual and actual.startswith(head.lower())),
        "clean_tree": clean,
    }
    if base:
        base_proc = _run_local_git(workspace, "merge-base", "--is-ancestor", base, "HEAD")
        checks["base_ancestor"] = bool(base_proc and base_proc.returncode == 0)
    if check_leak:
        # Never run the verifier until HEAD, tracked tree and base checks have passed.
        checks["leak_scan"] = _run_local_leak_scan(workspace) if all(checks.values()) else False
    return checks


def _remote_probe_script(workspace: str, head: str, base: str | None, check_leak: bool) -> str:
    ws = remote_ssh.shq(workspace)
    parts = [
        f"head=$(git -C {ws} rev-parse HEAD 2>/dev/null) || head=__ERR__",
        f"if out=$(git -C {ws} status --porcelain --untracked-files=no 2>/dev/null); then "
        'if [ -z "$out" ]; then dirty=0; else dirty=1; fi; else dirty=__ERR__; fi',
        'printf "HEAD=%s\\nDIRTY=%s\\n" "$head" "$dirty"',
    ]
    if base:
        b = remote_ssh.shq(base)
        parts.append(
            f"if git -C {ws} merge-base --is-ancestor {b} HEAD 2>/dev/null; then "
            'base_ok=1; else base_ok=0; fi; printf "BASE=%s\\n" "$base_ok"'
        )
    if check_leak:
        head_lc = head.lower()
        base_guard = ' && [ "$base_ok" = "1" ]' if base else ""
        parts.append(
            'head_lc=$(printf "%s" "$head" | tr "A-Z" "a-z"); git_ok=0; '
            f'case "$head_lc" in {head_lc}*) '
            f'if [ "$dirty" = "0" ]{base_guard}; then git_ok=1; fi ;; esac; '
            'if [ "$git_ok" = "1" ]; then '
            'trusted="$HOME/.slopmeister/checkout/bin/slopmeister"; '
            'patterns="${SLOPMEISTER_PRIVATE_PATTERNS:-'
            '$HOME/.config/slopmeister/private-patterns}"; '
            'if [ -x "$trusted" ] && '
            'qout=$(SLOPMEISTER_PRIVATE_PATTERNS="$patterns" "$trusted" quality '
            f"--root {ws} 2>&1) && "
            f'! printf "%s" "$qout" | grep -q "{SKIPPED_SCAN_MARKER}"; then '
            'echo "LEAK=1"; else echo "LEAK=0"; fi; else echo "LEAK=0"; fi'
        )
    return "; ".join(parts)


def _verify_remote(
    host: str, workspace: str, head: str, base: str | None, check_leak: bool
) -> dict[str, bool]:
    script = _remote_probe_script(workspace, head, base, check_leak)
    argv = remote_ssh.argv(Path.home(), host, script)
    try:
        proc = subprocess.run(
            argv, capture_output=True, text=True, timeout=CHECK_TIMEOUT, check=False
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        raise comm_wire.CommError(f"push verification probe failed: {error}") from None
    if proc.returncode != 0:
        raise comm_wire.CommError("push verification probe exited non-zero")
    probe: dict[str, str] = {}
    for line in proc.stdout.splitlines():
        key, sep, value = line.partition("=")
        if sep:
            probe[key.strip()] = value.strip()
    actual = probe.get("HEAD", "").lower()
    checks = {
        "head_match": bool(actual and actual != "__err__" and actual.startswith(head.lower())),
        "clean_tree": probe.get("DIRTY") == "0",
    }
    if base:
        checks["base_ancestor"] = probe.get("BASE") == "1"
    if check_leak:
        checks["leak_scan"] = probe.get("LEAK") == "1"
    return checks


def verify_push(
    host: str, workspace: str, head: str, base: str | None, check_leak: bool
) -> dict[str, bool]:
    """Verify HEAD, clean tracked tree, optional base ancestry and trusted leak scan."""
    if host == "local":
        return _verify_local(workspace, head, base, check_leak)
    return _verify_remote(host, workspace, head, base, check_leak)
