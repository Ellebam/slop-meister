"""Classify failed checks against the resolved base commit within a strict time cap."""

from collections.abc import Mapping, Sequence
from dataclasses import dataclass, replace
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time

from slopmeister.check import diagnostics, jobs, ownership, typecheck
from slopmeister.check.diagnostics import FailureItem
from slopmeister.errors import UsageError
from slopmeister.paths import ROOT

DEFAULT_PROBE_TIMEOUT = 15.0
MAX_PROBED_TESTS = 5
MAX_PROBED_FILES = 10

REGRESSION = "REGRESSION vs main"
PRE_EXISTING = "PRE-EXISTING on main"
NEW_ON_BRANCH = "NEW on branch"
UNKNOWN = "regression: unknown"

_TEMP_PATH = re.compile(r"/(?:tmp|private/tmp|var/folders)/[^\s'\",)]+")
_HEX_ADDR = re.compile(r"0x[0-9a-fA-F]+")
_STATIC_CHECKS = frozenset(
    {"ruff", "format", "typecheck", "vulture", "shellcheck", "quality", "render"}
)
_INFRA_TARGETS = frozenset({"missing-venv", "timeout", "cleanup", "unstarted"})


def _signature(item: FailureItem) -> str:
    msg = item.message.strip()
    if msg.startswith("AssertionError: "):
        msg = msg.removeprefix("AssertionError: ").strip()
    msg = _TEMP_PATH.sub("<tmp>", msg)
    msg = _HEX_ADDR.sub("<addr>", msg)
    return " ".join(msg.split())[:120]


def _wait_probe(proc: subprocess.Popen[bytes], remaining: float) -> tuple[int, bool]:
    try:
        jobs.wait_unreaped(proc, remaining)
        return proc.wait(), False
    except subprocess.TimeoutExpired:
        jobs.stop_group(proc)
        return jobs.EXIT_TIMEOUT, True


def _run_owned_probe(argv: Sequence[str], cwd: Path, deadline: float) -> tuple[int, str, bool]:
    """Run one probe command inside a tracked process group and clean up on exit or timeout."""
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        return jobs.EXIT_TIMEOUT, "", True
    job_root, _ = ownership.new_run()
    log = job_root / "probe.log"
    process: subprocess.Popen[bytes] | None = None
    try:
        with log.open("wb") as stream:
            probe_env = jobs._environment(job_root)
            probe_env.pop("PYTEST_ADDOPTS", None)
            process = subprocess.Popen(
                argv,
                cwd=cwd,
                stdout=stream,
                stderr=subprocess.STDOUT,
                start_new_session=True,
                env=probe_env,
            )
            rc, timed_out = _wait_probe(process, remaining)
        text = log.read_bytes().decode(errors="replace") if log.is_file() else ""
        return rc, text, timed_out
    except OSError as error:
        return jobs.EXIT_UNSTARTED, str(error), False
    finally:
        if process is not None and process.poll() is None:
            jobs.stop_group(process)
        ownership.stop_run(job_root)
        ownership.remove(job_root)


def _base_anchor(root: Path, env: Mapping[str, str]) -> str | None:
    try:
        resolved = typecheck.resolve_base(root, None, env)
        if resolved is None:
            return None
        anchor = typecheck._merge_base(root, resolved)
    except UsageError:
        return None
    head = typecheck._git(root, "rev-parse", "HEAD")
    dirty = typecheck._git(root, "status", "--porcelain")
    if head.returncode == 0 and head.stdout.strip() == anchor and not dirty.stdout.strip():
        return None
    return anchor


def _file_exists_at(root: Path, anchor: str, rel: str | None) -> bool:
    if not rel:
        return False
    return typecheck._git(root, "cat-file", "-e", f"{anchor}:{rel}").returncode == 0


def _probe_temp_dir(root: Path) -> Path:
    default = Path(tempfile.gettempdir()).resolve()
    parent = Path("/tmp") if default.is_relative_to(root) or default.is_relative_to(ROOT) else None
    folder = Path(tempfile.mkdtemp(prefix="slopmeister-reg-", dir=parent))
    os.chmod(folder, 0o700)
    return folder


def _prepare_base_copy(root: Path, anchor: str, deadline: float) -> tuple[Path, Path] | None:
    container = _probe_temp_dir(root)
    work = container / "base"
    work.mkdir(mode=0o700)
    clone_cmd = (
        "git",
        "clone",
        "--local",
        "--shared",
        "--no-checkout",
        "-c",
        "core.hooksPath=/dev/null",
        "-q",
        str(root),
        str(work),
    )
    rc, _, timed_out = _run_owned_probe(clone_cmd, root, deadline)
    if timed_out or rc != 0:
        shutil.rmtree(container, ignore_errors=True)
        return None
    co_cmd = (
        "git",
        "-C",
        str(work),
        "-c",
        "core.hooksPath=/dev/null",
        "checkout",
        "--detach",
        "-q",
        anchor,
    )
    rc, _, timed_out = _run_owned_probe(co_cmd, work, deadline)
    if timed_out or rc != 0:
        shutil.rmtree(container, ignore_errors=True)
        return None
    venv = root / ".venv"
    if venv.exists() and not (work / ".venv").exists():
        (work / ".venv").symlink_to(venv)
    return container, work


@dataclass(frozen=True)
class ProbeContext:
    work: Path
    root: Path
    anchor: str
    deadline: float


def _probe_pytest_group(group: Sequence[FailureItem], ctx: ProbeContext) -> dict[int, str]:
    labels: dict[int, str] = {}
    to_probe: list[tuple[int, FailureItem]] = []
    for idx, item in enumerate(group):
        test_file = item.target.split("::", 1)[0] if "::" in item.target else item.file
        if not test_file or "::" not in item.target:
            labels[idx] = UNKNOWN
        elif not _file_exists_at(ctx.root, ctx.anchor, test_file):
            labels[idx] = NEW_ON_BRANCH
        else:
            to_probe.append((idx, item))
    if not to_probe:
        return labels
    unique_nodes = list(dict.fromkeys(item.target for _, item in to_probe))[:MAX_PROBED_TESTS]
    python = str(ctx.work / ".venv/bin/python")
    argv = (
        python,
        "-m",
        "pytest",
        "-q",
        "-p",
        "no:cacheprovider",
        "--tb=short",
        "-rp",
        "-o",
        "addopts=",
        *unique_nodes,
    )
    outcome = _run_owned_probe(argv, ctx.work, ctx.deadline)
    return _score_pytest_probe(labels, to_probe, unique_nodes, outcome, ctx.work)


def _passed_nodes(text: str) -> set[str]:
    return {
        line.removeprefix("PASSED ").strip()
        for line in text.splitlines()
        if line.startswith("PASSED ")
    }


def _label_pytest_item(
    item: FailureItem,
    unique_nodes: Sequence[str],
    by_node: Mapping[str, FailureItem],
    passed: set[str],
) -> str:
    if item.target not in unique_nodes:
        return UNKNOWN
    if item.target in passed:
        return REGRESSION
    if base := by_node.get(item.target):
        return PRE_EXISTING if _signature(base) == _signature(item) else UNKNOWN
    return UNKNOWN


def _score_pytest_probe(
    labels: dict[int, str],
    to_probe: Sequence[tuple[int, FailureItem]],
    unique_nodes: Sequence[str],
    outcome: tuple[int, str, bool],
    work: Path,
) -> dict[int, str]:
    rc, text, timed_out = outcome
    if timed_out or rc == jobs.EXIT_UNSTARTED:
        return {**labels, **{idx: UNKNOWN for idx, _ in to_probe}}
    passed = _passed_nodes(text)
    if rc == 0:
        return {
            **labels,
            **{idx: (REGRESSION if item.target in passed else UNKNOWN) for idx, item in to_probe},
        }
    base_log = work / ".probe-pytest.log"
    base_log.write_text(text, encoding="utf-8")
    base_items = diagnostics.parse_log("pytest-probe", base_log, rc, work)
    base_log.unlink(missing_ok=True)
    by_node = {item.target: item for item in base_items}
    for idx, item in to_probe:
        labels[idx] = _label_pytest_item(item, unique_nodes, by_node, passed)
    return labels


def _static_argv(check_id: str, work: Path, files: Sequence[str]) -> tuple[str, ...] | None:
    venv = work / ".venv/bin"
    mapping: dict[str, tuple[str, ...]] = {
        "ruff": (str(venv / "ruff"), "check", "--output-format=concise", *files),
        "format": (str(venv / "ruff"), "format", "--check", *files),
        "typecheck": (
            str(venv / "ty"),
            "check",
            "--error-on-warning",
            "--output-format",
            "concise",
            "--python",
            str(work / ".venv"),
            "--",
            *files,
        ),
        "vulture": (str(venv / "vulture"),),
        "shellcheck": ("shellcheck", "--severity=warning", "--format=gcc", *files),
        "quality": (str(work / "bin/slopmeister"), "quality", "--root", str(work)),
        "render": (str(work / "bin/slopmeister"), "render", "--check"),
    }
    return mapping.get(check_id)


def _static_key(item: FailureItem) -> tuple[str | None, str, str]:
    return (item.file, item.target, _signature(item))


def _probe_static_group(
    check_id: str, group: Sequence[FailureItem], ctx: ProbeContext
) -> dict[int, str]:
    labels: dict[int, str] = {}
    existing: list[tuple[int, FailureItem]] = []
    for idx, item in enumerate(group):
        if item.file and not _file_exists_at(ctx.root, ctx.anchor, item.file):
            labels[idx] = REGRESSION
        else:
            existing.append((idx, item))
    files = list(dict.fromkeys(it.file for _, it in existing if it.file))[:MAX_PROBED_FILES]
    argv = _static_argv(check_id, ctx.work, files) if existing else None
    whole_repo = check_id in ("quality", "render", "vulture")
    if not argv or (not whole_repo and not files):
        return {**labels, **{idx: UNKNOWN for idx, _ in existing}}
    rc, text, timed_out = _run_owned_probe(argv, ctx.work, ctx.deadline)
    if timed_out or rc == jobs.EXIT_UNSTARTED:
        return {**labels, **{idx: UNKNOWN for idx, _ in existing}}
    if rc == 0:
        return {**labels, **{idx: REGRESSION for idx, _ in existing}}
    base_log = ctx.work / f".probe-{check_id}.log"
    base_log.write_text(text, encoding="utf-8")
    base_keys = {_static_key(it) for it in diagnostics.parse_log(check_id, base_log, rc, ctx.work)}
    base_log.unlink(missing_ok=True)
    for idx, item in existing:
        labels[idx] = PRE_EXISTING if _static_key(item) in base_keys else REGRESSION
    return labels


def _classify_group(
    check_id: str, group: Sequence[FailureItem], ctx: ProbeContext
) -> dict[int, str]:
    if check_id.startswith("pytest-"):
        return _probe_pytest_group(group, ctx)
    if check_id in _STATIC_CHECKS:
        return _probe_static_group(check_id, group, ctx)
    if check_id == "mutate":
        return {idx: REGRESSION for idx in range(len(group))}
    return {idx: UNKNOWN for idx in range(len(group))}


def classify_failures(
    items: Sequence[FailureItem],
    root: Path,
    env: Mapping[str, str],
    *,
    timeout: float = DEFAULT_PROBE_TIMEOUT,
) -> list[FailureItem]:
    """Attach regression-vs-main status to each failure item within `timeout` seconds."""
    if not items:
        return []
    deadline = time.monotonic() + timeout
    anchor = _base_anchor(root, env)
    if anchor is None:
        return [
            item if item.target in _INFRA_TARGETS else replace(item, regression=UNKNOWN)
            for item in items
        ]
    prepared = _prepare_base_copy(root, anchor, deadline)
    if prepared is None:
        return [
            item if item.target in _INFRA_TARGETS else replace(item, regression=UNKNOWN)
            for item in items
        ]
    container, work = prepared
    try:
        return _apply_groups(items, ProbeContext(work, root, anchor, deadline))
    finally:
        shutil.rmtree(container, ignore_errors=True)


def _apply_groups(items: Sequence[FailureItem], ctx: ProbeContext) -> list[FailureItem]:
    by_check: dict[str, list[tuple[int, FailureItem]]] = {}
    for pos, item in enumerate(items):
        if item.target not in _INFRA_TARGETS:
            by_check.setdefault(item.check_id, []).append((pos, item))
    updated = list(items)
    for check_id, indexed in by_check.items():
        group = [item for _, item in indexed]
        labels = _classify_group(check_id, group, ctx)
        for local_idx, (pos, item) in enumerate(indexed):
            updated[pos] = replace(item, regression=labels.get(local_idx, UNKNOWN))
    return updated
