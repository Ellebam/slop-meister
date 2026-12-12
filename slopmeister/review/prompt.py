"""Review target validation and prompt construction."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path

from slopmeister.review.schema import CrossToolReviewError, ReviewErrorCategory, review_json_schema


def normalize_read_dirs(directories: Sequence[str]) -> tuple[str, ...]:
    resolved = []
    for directory in directories:
        try:
            if not directory or not all(char.isprintable() for char in directory):
                raise ValueError
            path = Path(directory)
            if not path.is_absolute():
                raise ValueError
            path = path.resolve(strict=True)
            if not path.is_dir() or path == path.parent or not str(path).isprintable():
                raise ValueError
        except OSError, ValueError, RuntimeError:
            raise CrossToolReviewError(
                "--read-dir requires an absolute existing directory without control characters, "
                "other than the filesystem root",
                category=ReviewErrorCategory.START_PRECONDITION,
            ) from None
        resolved.append(str(path))
    return tuple(resolved)


@dataclass(frozen=True)
class ReviewTarget:
    prompt: str
    cwd: str = "."
    read_dirs: tuple[str, ...] = ()
    subject_manifest: str | None = None
    subject_scope: tuple[str, ...] = ()
    check_root: str | None = None
    scenarios: tuple[str, ...] = ()
    round_number: int = 1

    def __post_init__(self) -> None:
        object.__setattr__(self, "read_dirs", normalize_read_dirs(self.read_dirs))


def build_review_prompt(target: ReviewTarget) -> str:
    lines = [
        "Review this work like a colleague's pull request.",
        "Run any command or test needed to prove it in the real implementation (including any "
        "declared end-to-end environment), not only by reading the diff. Never change code or "
        "files, push, merge, release, run deploys or mutate any tracker.",
        f"Review root: {Path(target.cwd).resolve()}. Cite finding files relative to that root.",
        "Report only findings that are valid, reachable and proportionate: real defects and gaps "
        "affecting the task's acceptance, users, data or a required project rule. In failure, "
        "give the input or state and wrong result. In evidence, quote exact, nonempty file text "
        "or saved command output relative to the review root or as an absolute path under a "
        "directory you were given. A finding whose quote is not in its file is withheld from "
        "the worker. "
        + (
            "MUST-FIX is a security defect, data loss or unmet acceptance criterion; "
            "SHOULD-FIX is any other real defect or gap."
            if target.round_number < 2
            else f"This is review round {target.round_number}. Limit your review to the fix from "
            "the previous round and do not expand into unrelated areas. MUST-FIX is only real "
            "harm in normal use or a real security hole; SHOULD-FIX is any other real defect in "
            "that fix."
        ),
        "Do not report wording, naming, style, formatting or preference unless a required rule "
        "demands it (name that rule in failure). Omit minor style points and unlikely edge cases "
        "from findings, because minor style points and unlikely edge cases never start a fix "
        "round. When reviewing a fix, check only that fix.",
        *(
            ()
            if target.check_root
            else (
                "When reviewing an implemented change (not a plan) in a writable environment, "
                "add at least one input or flow of your own and, for changes with a visible UI "
                "where a headless route exists, capture and verify phone (390x844) and desktop "
                "(1440x900) screenshots outside the review root (never writing into the review "
                "root; for desktop skill windows, keep its no-copy rule and describe the viewed "
                "screenshot in text).",
            )
        ),
        "Check claims against delivered code, tests that fail before and pass after the change, "
        "weak assertions, error and cleanup paths, unrelated edits and unmet acceptance. Read "
        "touched code, direct callers and tests, then stop once this list and the Security Lens "
        "are covered.",
        "Challenge accidental complexity in the target and in your own remedies. Prefer the "
        "smallest behavior-preserving remedy and do not propose new machinery without "
        "demonstrated need. Security, data-loss, irreversible-operation, explicit-authority and "
        "recovery requirements are mandatory, not overengineering.",
        "Run the Security Lens over the target and name every mandatory check: secrets and "
        "sensitive-data handling; untrusted inputs and trust-boundary validation; "
        "authentication, authorization and privilege boundaries; injection, unsafe evaluation "
        "and command execution; output encoding, logging and data exposure; filesystem and path "
        "safety including traversal and temporary-file permissions; process isolation and "
        "lifecycle safety; resource exhaustion, blocking and denial-of-service risks; dependency "
        "and supply-chain integrity; and safe execution of target code during review or testing. "
        "Report in security_lens: finding is the 1-based index of the security finding or null "
        "when verified clean, checks lists every check run, evidence is one line.",
        *(_check_lines(target.check_root, target.scenarios) if target.check_root else ()),
        "Return only JSON matching this schema:",
        review_json_schema(check=bool(target.check_root)),
        "",
        target.prompt,
    ]
    if target.subject_scope:
        lines.extend(("", "The immutable directory subject contains only:", *target.subject_scope))
    return "\n".join(lines)


def _check_lines(check_root: str, scenarios: tuple[str, ...]) -> tuple[str, ...]:
    root = Path(check_root)
    return (
        f"This review is also the independent test. Guide: {root / 'guide.md'}. Working "
        "directory is a fresh checkout without dev tools, so run setup from the guide, README or "
        "CONTRIBUTING first. Run the change in the real implementation (including any declared "
        "end-to-end environment), run every guide scenario, then add at least one input or flow "
        "of your own to break it (for changes with a visible UI, capture phone 390x844 and "
        f"desktop 1440x900 headless-browser screenshots under {root / 'evidence'} when a "
        "headless route exists, keeping desktop skill's no-copy rule by describing viewed "
        "screenshots in text). Report defects that hold with evidence paths under "
        f"{root / 'evidence'}.",
        f"Save every scenario's stdout/stderr under {root / 'evidence'} and copy any quoted "
        f"checkout file there before cleanup. Cite paths relative to {root} (e.g. "
        "evidence/basic.out) with exact nonempty quotes; for empty-output success save a "
        "nonempty marker after confirming exit 0. Unverified quotes count as could_not_run.",
        "Report every scenario ID once as pass, fail or could_not_run with reason for non-pass. "
        "A scenario fails only when the product behaves wrongly. For setup, environment or guide "
        "faults, report could_not_run and name that fault in the reason, adding a guide finding "
        "when a guide step is wrong or impossible, then continue. Stop every started process "
        "before finishing and launch no other agents. Scenario IDs: " + ", ".join(scenarios) + ".",
    )
