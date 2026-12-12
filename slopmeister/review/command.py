"""Reviewer command construction and output normalization."""

from __future__ import annotations

from collections.abc import Sequence
from contextlib import suppress
import json
import os
from pathlib import Path
import re
import tempfile
import tomllib

from slopmeister import paths
from slopmeister.review.config import load_config
from slopmeister.review.prompt import ReviewTarget, build_review_prompt
from slopmeister.review.schema import (
    CrossToolReviewError,
    ReviewDirection,
    ReviewErrorCategory,
    review_json_schema,
)


def _review_schema_file_path(check: bool) -> str:
    descriptor, name = tempfile.mkstemp(prefix="cross-tool-review-schema-", suffix=".json")
    path = Path(name)
    try:
        os.chmod(path, 0o600)
        with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
            handle.write(review_json_schema(check))
    except Exception:
        with suppress(OSError):
            os.close(descriptor)
        path.unlink(missing_ok=True)
        raise
    return str(path)


def _schema_file_from_argv(argv: Sequence[str]) -> Path | None:
    try:
        index = list(argv).index("--output-schema") + 1
    except ValueError:
        return None
    if index < len(argv) and Path(argv[index]).name.startswith("cross-tool-review-schema-"):
        return Path(argv[index])
    return None


def cleanup_schema_file(argv: Sequence[str]) -> None:
    path = _schema_file_from_argv(argv)
    if path is not None:
        path.unlink(missing_ok=True)


def build_review_command(
    direction: ReviewDirection,
    target: ReviewTarget,
    **options,
) -> list[str]:
    settings = options.get("config") or load_config()
    prompt = build_review_prompt(target)
    model, effort = settings.for_direction(direction)
    if direction.reviewer == "codex":
        env = options.get("env") or os.environ
        home = Path(env.get("CODEX_HOME") or Path(env.get("HOME") or Path.home()) / ".codex")
        return _codex_command((model, effort), prompt, target, home)
    if direction.reviewer == "claude":
        return _claude_command((model, effort), target)
    schema = review_json_schema(bool(target.check_root))
    return agy_command((model, effort), schema, prompt, target.read_dirs)


# agy reads the launch's settings over the user's, so a user-level true could spend credits.
AGY_SETTINGS = {"useG1Credits": False, "showFeedbackSurvey": False}


def agy_command(
    settings: tuple[str, str], schema: str, prompt: str, directories: Sequence[str] = ()
) -> list[str]:
    """agy read-only: plan mode in its sandbox, so it neither writes nor runs a changing command."""
    model, effort = settings
    return [
        "agy", "--model", model, "--effort", effort, "--mode", "plan", "--sandbox",
        "--disable-slash-commands", "--settings", json.dumps(AGY_SETTINGS),
        "--output-format", "json", "--json-schema", schema,
        *(item for path in directories for item in ("--add-dir", path)), "--print", prompt,
    ]  # fmt: skip


def _mcp_overrides(cwd: str, codex_home: Path) -> list[str]:
    """A write adapter refuses every parent but the workspace's interactive client, and a
    required server that fails ends the session, so the reviewer loads none of them. The
    profile's servers are off too, the review has no authority to run them."""
    return mcp_off(codex_home / "config.toml", Path(cwd) / ".codex/config.toml")


def mcp_off(*configs: Path) -> list[str]:
    """One Codex override that turns off every MCP server the given configuration files name."""
    servers: dict = {}
    for config in configs:
        if config.is_file():
            servers |= tomllib.loads(config.read_text()).get("mcp_servers", {})
    if not servers:
        return []
    # Codex refuses a server without a transport when it has not loaded an untrusted
    # workspace's file, so each entry carries a placeholder of the declared kind. The declared
    # value stays out of argv, a URL can hold credentials.
    disabled = ",".join(
        f'{json.dumps(name)}={{enabled=false,{"url" if "url" in server else "command"}="disabled"}}'
        for name, server in servers.items()
    )
    return ["--config", f"mcp_servers={{{disabled}}}"]


def _codex_command(
    settings: tuple[str, str], prompt: str, target: ReviewTarget, codex_home: Path
) -> list[str]:
    model, effort = settings
    return [
        "codex",
        "exec",
        # The reviewer runs commands and the guide's tests, so its sandbox stays off, as in an
        # ask-first session on Linux. Approvals keep Codex's automatic reviewer, because bypass
        # mode needs a plot's opt-in. Its prompt forbids changes.
        "--config",
        'approval_policy="on-request"',
        "--config",
        'approvals_reviewer="auto_review"',
        "--config",
        'sandbox_mode="danger-full-access"',
        # A plugin marketplace refresh and the turn-end notify program both outlive the CLI
        # and trip the group check, and the reviewer needs neither.
        "--disable",
        "plugins",
        "--model",
        model,
        "--config",
        f"model_reasoning_effort={effort!r}",
        "--config",
        "notify=[]",
        *_mcp_overrides(target.cwd, codex_home),
        "--ephemeral",
        "--output-schema",
        _review_schema_file_path(bool(target.check_root)),
        prompt,
    ]


def _claude_rules() -> str:
    """The rendered deny list and classifier text, the rules restricted mode drops with the home.

    They come from the checkout that runs the review, so a reviewed branch cannot weaken them.
    Allow rules would skip the classifier and the reviewer runs no hooks, so neither goes along.
    """
    source = paths.DIST / "claude/settings.json"
    try:
        rendered = json.loads(source.read_text(encoding="utf-8"))
        deny, guidance = rendered["permissions"]["deny"], rendered["autoMode"]["soft_deny"]
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise _no_rules(source) from error
    for rules in (deny, guidance):
        usable = isinstance(rules, list) and all(isinstance(r, str) and r.strip() for r in rules)
        if not rules or not usable:
            raise _no_rules(source)
    return json.dumps({"permissions": {"deny": deny}, "autoMode": {"soft_deny": guidance}})


def _no_rules(source: Path) -> CrossToolReviewError:
    return CrossToolReviewError(
        f"the Claude reviewer needs the deny list and classifier text from {source}, "
        "run `bin/slopmeister render`",
        category=ReviewErrorCategory.START_PRECONDITION,
    )


def _claude_command(settings: tuple[str, str], target: ReviewTarget) -> list[str]:
    model, effort = settings
    command = [
        "claude",
        "-p",
        "--model",
        model,
        "--effort",
        effort,
        # Restricted mode refuses bypass, and the explicit mode overrides a bypass default.
        "--permission-mode",
        "auto",
        "--tools",
        "Bash,Read,Grep,Glob",
        "--restricted",
        "--settings",
        _claude_rules(),
        "--strict-mcp-config",
        "--no-session-persistence",
        "--output-format",
        "json",
        "--json-schema",
        review_json_schema(bool(target.check_root)),
    ]
    # The checker's file tools reach the guide and its own saved evidence.
    directories = [*target.read_dirs, *([target.check_root] if target.check_root else [])]
    if directories:
        command.extend(["--add-dir", *directories])
    return command


def extract_review_json(raw: str) -> str:
    text = raw.strip()
    decoder = json.JSONDecoder()
    try:
        _, end = decoder.raw_decode(text)
    except json.JSONDecodeError:
        pass
    else:
        if not text[end:].strip():
            return text
    fenced = _json_candidates(
        re.finditer(r"```(?:json)?\s*(.*?)```", text, re.I | re.S), decoder, 1
    )
    if fenced:
        return fenced
    embedded = _json_candidates(re.finditer(r"{", text), decoder, 0)
    if embedded:
        return embedded
    raise CrossToolReviewError(
        "review output does not contain reviewer JSON",
        category=ReviewErrorCategory.INVALID_REVIEWER_JSON,
    )


def _json_candidates(matches, decoder: json.JSONDecoder, group: int) -> str:
    candidates = []
    for match in matches:
        candidate = match.group(group).strip() if group else match.string[match.start() :]
        try:
            payload, end = decoder.raw_decode(candidate)
        except json.JSONDecodeError:
            continue
        if isinstance(payload, dict) and (group or "findings" in payload):
            candidates.append(candidate[:end])
    if len(candidates) == 1:
        return candidates[0]
    if len(candidates) > 1:
        label = "blocks" if group else "objects"
        raise CrossToolReviewError(
            f"review output contains multiple JSON {label}",
            category=ReviewErrorCategory.INVALID_REVIEWER_JSON,
        )
    return ""


CLAUDE_USAGE = (
    "input_tokens",
    "cache_creation_input_tokens",
    "cache_read_input_tokens",
    "output_tokens",
)
# Codex ends its stderr progress with this total of uncached input and output tokens.
CODEX_TOKENS = re.compile(r"^tokens used\n([0-9][0-9,]*)$", re.M)


def reviewer_usage(direction: ReviewDirection, stdout: str, stderr: str) -> dict[str, int] | None:
    """The token counts the reviewer CLI reports, by its own names, or None when it reports none."""
    if direction.reviewer == "codex":
        totals = CODEX_TOKENS.findall(stderr)
        return {"tokens_used": int(totals[-1].replace(",", ""))} if totals else None
    try:
        usage = json.loads(stdout).get("usage")
    except json.JSONDecodeError, AttributeError:
        return None
    if not isinstance(usage, dict):
        return None
    counts = {key: usage[key] for key in CLAUDE_USAGE if type(usage.get(key)) is int}
    return counts or None


def normalize_review_stdout(direction: ReviewDirection, stdout: str) -> str:
    if direction.reviewer == "claude":
        stdout = _claude_envelope(stdout)
    if direction.reviewer == "agy":
        stdout = _agy_envelope(stdout)
    return extract_review_json(stdout)


def _agy_envelope(stdout: str) -> str:
    try:
        payload = json.loads(stdout)
    except json.JSONDecodeError:
        return stdout
    if not isinstance(payload, dict) or "findings" in payload:
        return stdout
    output = payload.get("structured_output")
    if isinstance(output, str):
        return output
    if isinstance(output, dict):
        return json.dumps(output)
    raise CrossToolReviewError(
        "agy reviewer envelope is missing structured_output", category="INVALID_REVIEWER_JSON"
    )


def _claude_envelope(stdout: str) -> str:
    try:
        payload = json.loads(stdout)
    except json.JSONDecodeError:
        return stdout
    if not isinstance(payload, dict) or "findings" in payload:
        return stdout
    if payload.get("is_error") is True:
        raise CrossToolReviewError(
            "Claude reviewer returned an error envelope", category="INVALID_REVIEWER_JSON"
        )
    if "result" not in payload:
        raise CrossToolReviewError(
            "Claude reviewer envelope is missing result", category="INVALID_REVIEWER_JSON"
        )
    result = payload["result"]
    if isinstance(result, str):
        return result
    if isinstance(result, dict):
        return json.dumps(result)
    raise CrossToolReviewError(
        "Claude reviewer envelope result has invalid type", category="INVALID_REVIEWER_JSON"
    )
