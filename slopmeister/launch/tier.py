"""The model tier of a launch: the default of its task kind, or one override with a reason."""

from __future__ import annotations

import json
import os
from pathlib import Path
import tempfile

from slopmeister.launch import arguments
from slopmeister.launch.model import Launch, die
from slopmeister.review.config import TIERS, ReviewerConfig, load_config
from slopmeister.review.redact import redact

REASON_LIMIT = 200
NEVER_LIGHT = ("review", "testing")


def _refusal(launch: Launch, config: ReviewerConfig) -> str:
    selected = launch.model_set or any(
        arguments.selector(launch.tool, launch.extra, setting) for setting in ("model", "effort")
    )
    reason = launch.tier_reason.strip()
    checks = (
        (
            launch.tool == "opencode",
            "--kind and --tier need Claude Code, Codex or agy, see docs/opencode.md",
        ),
        (
            bool(launch.kind) and launch.kind not in config.kinds,
            f"--kind must be one of {', '.join(config.kinds)}, got '{launch.kind}'",
        ),
        (
            bool(launch.tier) and launch.tier not in TIERS,
            f"--tier must be default or light, got '{launch.tier}'",
        ),
        (
            bool(launch.tier)
            and not (reason and reason.isprintable() and len(reason) <= REASON_LIMIT)
            or reason.startswith("-"),
            f"--tier needs a reason after the tier, one printable line of at most {REASON_LIMIT} "
            "characters that does not start with a dash",
        ),
        (
            selected,
            "--kind and --tier pick the model and the effort, drop --model and the native "
            "model or effort option",
        ),
        (
            launch.redispatch and bool(launch.kind),
            "a redispatch keeps the saved model, --kind is refused; only --tier default <reason> "
            "moves a worker up",
        ),
    )
    return next((message for failed, message in checks if failed), "")


def _default_only(launch: Launch) -> str:
    """Why this launch cannot start on the light tier, empty when it can."""
    checks = (
        (launch.kind in NEVER_LIGHT, "a review or a test of a result runs on the default tier"),
        (bool(launch.proof_for), "a proof session tests a result on the default tier"),
        (
            launch.weekly_update or launch.weekly_housekeeping,
            "a weekly session runs on the default tier",
        ),
        (launch.redispatch, "a redispatch never moves a worker down"),
        (launch.tool == "agy", "agy has no light model"),
        (not launch.light_allowed, f"plot {launch.plot} does not allow the light tier"),
    )
    return next((message for failed, message in checks if failed), "")


def apply(launch: Launch) -> None:
    """Turn --kind and --tier into the model of this launch. Runs after the plot policy and the
    proof check, and before the issue claim, so the result is claimed, observed and saved like a
    named model. The default selection adds the tier's effort, which keeps the native arguments
    the caller's own until then."""
    if not (launch.kind or launch.tier):
        return
    config = load_config()
    if refusal := _refusal(launch, config):
        raise die(refusal)
    override = launch.tier
    launch.tier_reason = redact(launch.tier_reason.strip())
    wanted = override or config.kinds[launch.kind]
    if wanted == "light" and (blocked := _default_only(launch)):
        if override:
            raise die(f"--tier light is refused, {blocked}")
        print(f"plot-session: {blocked}, kind {launch.kind} starts on the default tier")
        wanted = "default"
    launch.tier = wanted
    launch.model = config.tier(launch.tool, wanted)[0]
    launch.model_set = True


def _saved(path: Path) -> dict:
    try:
        with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW), encoding="utf-8") as handle:
            record = json.loads(handle.read())
    except OSError, ValueError:
        return {}
    return record if isinstance(record, dict) else {}


def _branches(launch: Launch) -> list[str]:
    """Every branch this launch delivers on. A repository without a push branch uses the name."""
    repos = [launch.repo, *launch.repositories] if launch.repo else []
    resolved = (str(Path(repo).expanduser().resolve()) for repo in repos)
    return sorted({launch.push_branches.get(repo, launch.name) for repo in resolved}) or [
        launch.name
    ]


def save(launch: Launch) -> None:
    """Keep the tier of a delivered launch with its delivery branches. A redispatch that moves a
    worker up keeps the kind and the branches of the first launch."""
    if not launch.tier:
        return
    earlier = _saved(launch.tier_file) if launch.redispatch else {}
    kept = earlier.get("branches")
    record = {
        "tier": launch.tier,
        "kind": launch.kind or str(earlier.get("kind", "")),
        "reason": launch.tier_reason,
        "model": launch.model,
        "branches": [str(name) for name in kept] if isinstance(kept, list) else _branches(launch),
    }
    # A new private file replaces the record, so a link planted at its path is never written to.
    descriptor, fresh = tempfile.mkstemp(dir=launch.tier_file.parent, prefix=launch.tier_file.name)
    with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(record) + "\n")
    os.replace(fresh, launch.tier_file)
    # JSON encoding keeps the free-text reason from injecting terminal controls into the report.
    kind = f" (kind {record['kind']})" if record["kind"] else ""
    print(f"  tier: {launch.tier}{kind}")
    if launch.tier_reason:
        print("  tier reason: " + json.dumps(launch.tier_reason))
