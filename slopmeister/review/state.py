"""Final review-result storage and per-delivery round history."""

import argparse
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import tempfile

from slopmeister.review.schema import CrossToolReviewError, ReviewDirection
from slopmeister.session.launch_identity import private_json, state_home

RESULT_KEYS = {"gate", "exit_code"}
OPTIONAL_KEYS = {"candidate", "elapsed_seconds", "usage", "head", "board_answer"}
HEX_ID = re.compile(r"[0-9a-f]{40}|[0-9a-f]{64}")
MAX_ROUNDS = 2


def _git(cwd: Path | str, *args: str) -> str | None:
    try:
        res = subprocess.run(
            ["git", *args],
            cwd=cwd,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=30,
        )
    except OSError, subprocess.SubprocessError:
        return None
    return res.stdout.strip() if res.returncode == 0 else None


def _git_common(cwd: str) -> Path:
    found = _git(cwd, "rev-parse", "--path-format=absolute", "--git-common-dir")
    if not found:
        raise CrossToolReviewError(
            "cannot establish repository review identity", category="START_PRECONDITION"
        )
    return Path(found).resolve()


def result_path(args: argparse.Namespace, task: str) -> Path:
    direction = getattr(args, "direction", None)
    agy = direction is not None and ReviewDirection(direction).reviewer == "agy"
    name = f"{task}-{args.mode}{'-agy' if agy else ''}.json"
    if getattr(args, "subject_manifest", None):
        git = Path.cwd() / ".git"
        if git.exists() or git.is_symlink():
            raise CrossToolReviewError(
                "directory subject requires a directory launcher workspace",
                category="START_PRECONDITION",
            )
        return state_home() / "cross-tool-review/results/directory" / name
    target = Path(args.cwd).resolve(strict=True)
    if target != Path.cwd().resolve():
        raise CrossToolReviewError(
            "repository review target must be the launcher workspace",
            category="START_PRECONDITION",
        )
    return _git_common(str(target)) / "slopmeister-config/reviews" / name


def _prepare_directory(path: Path) -> None:
    path.mkdir(mode=0o700, parents=True, exist_ok=True)
    info = path.stat()
    if path.is_symlink() or info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != 0o700:
        raise ValueError("review result directory must be owned and private")


def save_result(
    path: Path, gate: str, outcome: tuple[int, str | None], cost: dict | None = None
) -> None:
    """`cost` holds an executed review's run time and reported token use; an exemption has none."""
    code, candidate = outcome
    _prepare_directory(path.parent)
    descriptor, temporary = tempfile.mkstemp(dir=path.parent, prefix=path.name, suffix=".part")
    part = Path(temporary)
    try:
        os.chmod(part, 0o600)
        with os.fdopen(descriptor, "w") as stream:
            value = {"gate": gate, "exit_code": code}
            if candidate is not None:
                value["candidate"] = candidate
            value |= cost or {}
            json.dump(value, stream)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(part, path)
    finally:
        part.unlink(missing_ok=True)


def read_record(path: Path) -> dict:
    value = private_json(path, "review result file")
    gate, code = value.get("gate"), value.get("exit_code")
    if (
        not RESULT_KEYS <= set(value) <= RESULT_KEYS | OPTIONAL_KEYS
        or not isinstance(gate, str)
        or not gate
    ):
        raise ValueError("invalid review result")
    if type(code) is not int or code not in (0, 1):
        raise ValueError("invalid review result exit code")
    for key in ("candidate", "head"):
        item = value.get(key)
        if item is not None and (not isinstance(item, str) or not HEX_ID.fullmatch(item)):
            raise ValueError(f"invalid review result {key}")
    answer = value.get("board_answer")
    if answer is not None and (type(answer) is not int or answer < 1):
        raise ValueError("invalid review result board_answer")
    return value


def read_result(path: Path) -> tuple[str, int, str | None]:
    value = read_record(path)
    return value["gate"], value["exit_code"], value.get("candidate")


def _default_ref(workspace: Path) -> str:
    origin = _git(workspace, "symbolic-ref", "-q", "refs/remotes/origin/HEAD") or ""
    return origin if origin.startswith("refs/remotes/origin/") else "refs/remotes/origin/main"


def _anc(workspace: Path, commit: str, ref: str) -> bool:
    return _git(workspace, "merge-base", "--is-ancestor", commit, ref) is not None


def review_head(workspace: Path | None, mode: str, candidate: bool) -> str | None:
    if workspace is None or candidate:
        return None
    commit = _git(workspace, "rev-parse", "--verify", "HEAD^{commit}")
    if not commit or (mode == "diff" and _anc(workspace, commit, _default_ref(workspace))):
        return None
    return commit


def archives(path: Path) -> list[tuple[int, Path]]:
    if not path.parent.is_dir():
        return []
    pattern = re.compile(rf"^{re.escape(path.stem)}\.round-([1-9][0-9]*)\.json$")
    return sorted((int(m[1]), p) for p in path.parent.iterdir() if (m := pattern.fullmatch(p.name)))


def _landed(path: Path, workspace: Path | None) -> tuple[int | None, str, int] | None:
    base, suffix = path.stem.removesuffix("-agy"), "-agy" if path.stem.endswith("-agy") else ""
    diff = (
        path
        if base.endswith("-diff")
        else (path.with_name(f"{base[:-5]}-diff{suffix}.json") if base.endswith("-plan") else None)
    )
    if not (workspace and diff):
        return None
    ref = _default_ref(workspace)
    items: list[tuple[int | None, Path]] = [
        *([(None, diff)] if diff.exists() or diff.is_symlink() else []),
        *reversed(archives(diff)),
    ]
    for num, item in items:
        if (head := read_record(item).get("head")) and _anc(workspace, head, ref):
            return num, head, item.stat().st_mtime_ns
    return None


def delivery_rounds(
    path: Path, workspace: Path | None, *, include_active: bool = False
) -> tuple[list[int], list[dict]]:
    found = archives(path)
    entries = [(p, read_record(p)) for _, p in found]
    live = (
        [(path, read_record(path))]
        if include_active and (path.exists() or path.is_symlink())
        else []
    )
    nums = [n for n, _ in found]
    if not (workspace and (landed := _landed(path, workspace))):
        return nums, [r for _, r in entries + live]
    num, head, landed_mtime = landed
    if path.stem.removesuffix("-agy").endswith("-diff"):
        return nums, [] if num is None else [
            r for (n, _), (_, r) in zip(found, entries, strict=True) if n > num
        ] + [r for _, r in live]
    return nums, [
        r
        for p, r in entries + live
        if not (
            (h := r.get("head"))
            and _anc(workspace, h, head)
            and (h != head or p.stat().st_mtime_ns <= landed_mtime)
        )
    ]


def archive_result(path: Path, number: int, board_answer: int | None = None) -> Path:
    record = read_record(path)
    archive = path.with_name(f"{path.stem}.round-{number}.json")
    if board_answer is not None:
        extra = {k: v for k, v in record.items() if k not in {"gate", "exit_code", "candidate"}}
        save_result(
            path,
            record["gate"],
            (record["exit_code"], record.get("candidate")),
            extra | {"board_answer": board_answer},
        )
    os.rename(path, archive)
    return archive
