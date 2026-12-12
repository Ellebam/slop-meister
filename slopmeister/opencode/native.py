"""Find OpenCode, the provider variables its configuration names, and its session evidence."""

from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from slopmeister.launch.model import delivered
from slopmeister.paths import DIST
from slopmeister.session.secret_env import REFERENCE

PERMISSION = DIST / "opencode/permission.json"
ENV_REFERENCE = re.compile(r"\{env:([A-Za-z_][A-Za-z0-9_]*)\}")
# A string, or a comment of the JSON with comments that OpenCode reads. An unclosed block comment
# runs to the end of the file.
COMMENT = re.compile(r'"(?:\\.|[^"\\])*"|//[^\n]*|/\*.*?(?:\*/|\Z)', re.DOTALL)
# A provider key comes through op run from a reference in this file of NAME=op://... lines, so no
# startup file and no agent shell holds it, see docs/opencode.md.
KEYS = ".config/slopmeister/opencode.env"
KEY_REFERENCE = re.compile(r"^([A-Za-z_][A-Za-z0-9_]*)=(op://.*)$", re.MULTILINE)
COMMAND_SECONDS = 60


class Blocked(ValueError):
    """An OpenCode run that cannot start or cannot be proven, never a verdict on the subject."""

    def __init__(self, reason: str, cause: str, fix: str) -> None:
        super().__init__(f"{reason}: {cause}. Fix: {fix}.")
        self.reason = reason


@dataclass(frozen=True)
class Store:
    """The OpenCode executable, the directory its sessions belong to and its environment."""

    binary: str
    directory: Path
    env: Mapping[str, str]


def binary(path: str | None = None) -> str:
    found = shutil.which("opencode", path=path)
    if not found:
        raise Blocked(
            "opencode not found",
            "no opencode executable on PATH",
            "install OpenCode or add it to PATH",
        )
    return found


def _config_files(env: Mapping[str, str]) -> list[Path]:
    if env.get("OPENCODE_CONFIG"):
        return [Path(env["OPENCODE_CONFIG"])]
    base = Path(env.get("XDG_CONFIG_HOME") or Path(env.get("HOME", "~")) / ".config")
    return [base.expanduser() / "opencode" / name for name in ("opencode.json", "opencode.jsonc")]


def active(text: str) -> str:
    """The configuration without its comments, so a commented-out provider selects no key."""
    return COMMENT.sub(lambda found: found[0] if found[0].startswith('"') else " ", text)


def provider_names(env: Mapping[str, str]) -> list[str]:
    """Variable names only, the values stay in the environment and never pass through here."""
    names: set[str] = set()
    for path in _config_files(env):
        if path.is_file():
            names.update(ENV_REFERENCE.findall(active(path.read_text(errors="replace"))))
    return sorted(names)


def keys_file(env: Mapping[str, str]) -> Path:
    return Path(env.get("HOME", "~")).expanduser() / KEYS


def fetched(env: Mapping[str, str]) -> dict[str, str]:
    """The key file's references for the provider variables the environment lacks, and no other
    line of it, so the file can neither replace a set key nor a variable the launcher owns."""
    path = keys_file(env)
    text = path.read_text(errors="replace") if path.is_file() else ""
    referenced = {name: value.strip() for name, value in KEY_REFERENCE.findall(text)}
    return {
        name: referenced[name]
        for name in provider_names(env)
        if not env.get(name) and REFERENCE.fullmatch(referenced.get(name, ""))
    }


def require_provider(env: Mapping[str, str]) -> list[str]:
    names, found = provider_names(env), fetched(env)
    for name in names:
        if not env.get(name) and name not in found:
            raise Blocked(
                f"provider variable {name} unset",
                f"the OpenCode configuration references {{env:{name}}} and it is empty here",
                f"add the line {name}=op://<vault>/<item>/<field> to ~/{KEYS}",
            )
    return names


def permission(unattended: bool) -> dict:
    """The rendered map asks first. An ask shows a menu, so an opted-in session keeps none.

    The rendered deny rules remain in both modes.
    """
    rules = json.loads(PERMISSION.read_text())
    if unattended:
        rules["bash"] = {
            form: "allow" if value == "ask" else value for form, value in rules["bash"].items()
        }
    return rules


def _json(store: Store, *args: str, empty: object = None) -> object:
    """Read through a file, not a pipe, so a large export never depends on pipe flushing at exit."""
    label = "opencode " + " ".join(args[:2])
    try:
        with tempfile.TemporaryFile() as output:
            done = subprocess.run(
                [store.binary, *args], cwd=store.directory, env=dict(store.env), stdout=output,
                stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL, timeout=COMMAND_SECONDS,
            )  # fmt: skip
            output.seek(0)
            text = output.read().decode(errors="replace")
    except (OSError, subprocess.TimeoutExpired) as error:
        raise Blocked(
            "no native evidence", f"{label} did not complete: {error}", "retry"
        ) from error
    if done.returncode:
        cause = f"{label} exited {done.returncode}"
        raise Blocked("no native evidence", cause, "check that the OpenCode store is readable")
    if not text.strip() and empty is not None:
        return empty
    try:
        return json.loads(text)
    except ValueError as error:
        cause = f"{label} returned incomplete JSON ({len(text)} characters): {error}"
        raise Blocked("no native evidence", cause, "rerun it by hand and compare") from error


def sessions(store: Store) -> list[dict]:
    listed = _json(store, "session", "list", "--format", "json", empty=[])
    if not isinstance(listed, list):
        raise Blocked("no native evidence", "expected a session list", "check session list")
    real = os.path.realpath(store.directory)
    return [row for row in listed if isinstance(row, dict) and row.get("directory") == real]


def export(store: Store, session: str) -> dict:
    data = _json(store, "export", session)
    if not isinstance(data, dict):
        raise Blocked("no native evidence", "expected a session object", "check export")
    return data


def first_prompt(exported: dict) -> str | None:
    for message in exported.get("messages", []):
        if message.get("info", {}).get("role") == "user":
            parts = message.get("parts", [])
            texts = (
                p.get("text", "")
                for p in parts
                if p.get("type") == "text" and not p.get("synthetic")
            )
            return "".join(texts)
    return None


def receipt(exported: dict) -> dict:
    """The fields that prove the session, never the conversation itself."""
    info = exported.get("info", {})
    replies = [
        m.get("info", {})
        for m in exported.get("messages", [])
        if m.get("info", {}).get("role") == "assistant"
    ]
    prompt = first_prompt(exported) or ""
    last = replies[-1] if replies else {}
    error = last.get("error") or {}
    return {
        "session": info.get("id"),
        "directory": info.get("directory"),
        "prompt_sha256": hashlib.sha256(prompt.encode()).hexdigest(),
        "models": sorted(
            {
                f"{r['providerID']}/{r['modelID']}"
                for r in replies
                if r.get("providerID") and r.get("modelID")
            }
        ),
        "finish": last.get("finish"),
        "error": error.get("name"),
    }


def find(store: Store, prompt: str, since_ms: int) -> tuple[dict, dict]:
    """The one session in this directory, created after the launch, whose first prompt is ours."""
    matches = []
    for row in sessions(store):
        if int(row.get("created", 0)) < since_ms:
            continue
        exported = export(store, row["id"])
        if delivered(first_prompt(exported), prompt):
            matches.append(exported)
    if len(matches) != 1:
        raise Blocked(
            "no native evidence",
            f"{len(matches)} sessions in {store.directory} carry the exact prompt since the launch",
            "inspect with opencode session list in that directory, never relaunch over a worker",
        )
    return matches[0], receipt(matches[0])
