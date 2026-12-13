"""The launch being prepared, and the two ways a launch stops before delivery."""

from __future__ import annotations

from collections.abc import Callable, Iterator
from dataclasses import dataclass, field
import os
from pathlib import Path
import time

from slopmeister.paths import CODEX_BINARY, codex_home, main_checkout
from slopmeister.paths import ROOT as ROOT

RED = "\033[0;31m"
REPORT = "; stop and report this to the operator"
NC = "\033[0m"
CODEX_PROCESS = "codex --no-daemon"
CLAUDE_PROCESS = "remote-control={name}($| )"
# The census names these workers by their own kind, and no other tool may take over theirs.
SEPARATE_TOOLS = ("opencode", "agy")
FAST_PAUSES = (
    0.05,
    0.1,
    0.15,
    0.2,
    0.25,
    0.25,
    0.25,
    0.25,
    0.25,
    0.25,
    0.25,
    0.25,
    0.25,
    0.25,
    0.5,
    0.5,
    0.5,
    0.5,
    1.0,
)
pause: Callable[[float], None] = time.sleep


def poll_steps(budget: float, pauses: tuple[float, ...] = FAST_PAUSES) -> Iterator[float]:
    """Yield progressive pause durations summing to budget (compatible with stubbed pause)."""
    remaining = float(budget)
    index = 0
    while remaining > 1e-9:
        step = min(pauses[min(index, len(pauses) - 1)], remaining)
        yield round(step, 6)
        remaining -= step
        index += 1


class Stop(Exception):
    """End the launch with an exit code; the text, when any, goes to stderr."""

    def __init__(self, code: int, text: str = "") -> None:
        super().__init__(text)
        self.code = code
        self.text = text


def die(message: str) -> Stop:
    return Stop(1, f"{RED}Error: {message}{NC}")


def plain(message: str) -> Stop:
    return Stop(1, message)


# The home-installed op reads this mark and then picks the tier of an op run and refuses
# value-printing commands, see docs/1password-access.md. Without it, the operator's own
# terminals keep the real op.
BROKER_MARK = "SLOPMEISTER_SECRET_BROKER=1"


# A failed inbox setup ends the first prompt with this fixed text, through this unexported
# shell variable, so delivery checks accept exactly one variant of the kickoff.
NOTICE_VARIABLE = "inbox_notice"

INBOX_NOTICE = (
    "\n\nLauncher notice: this session's task inbox could not be set up. Set it up through the "
    "plot-session skill's communicate.md, then report the failure with task status."
)


def delivered(prompt: str | None, kickoff: str) -> bool:
    return prompt in (kickoff, kickoff + INBOX_NOTICE)


def shq(value: str) -> str:
    """Single-quote a value for the shell line the tab runs, the idiom the receipts pin."""
    return "'" + value.replace("'", "'\\''") + "'"


@dataclass
class Delivery:
    pid: int
    evidence: str = ""
    session: str = ""


@dataclass
class Launch:
    plot: str
    name: str
    repo_arg: str
    tool: str = "claude"
    issue: str = ""
    issue_id: str = ""
    note: str = ""
    handoff: str = ""
    model: str = ""
    redispatch: bool = False
    reload: bool = False
    confirm: bool = False
    confirm_timeout: int | None = None
    tool_set: bool = False
    codex_root: Path | None = None
    resume: str | None = None
    abandon: bool = False
    weekly_update: bool = False
    weekly_housekeeping: bool = False
    proof_for: str = ""
    proof_handle: str = ""
    managed_by: str = ""
    manager_run: str = ""
    directory_requested: bool = False
    model_set: bool = False
    kind: str = ""
    tier: str = ""
    tier_reason: str = ""
    light_allowed: bool = False
    unattended: bool = False
    extra: list[str] = field(default_factory=list)
    repositories: list[str] = field(default_factory=list)
    push_branches: dict[str, str] = field(default_factory=dict)
    delivery: str = ""
    tasks: str = ""
    repo: Path | None = None
    claim_managed: bool = False
    claim_closed: bool = False
    claim_target: str = ""
    claim_model: str = ""
    lock_fd: int | None = None
    wt_file: str = ""
    wt_file_name: str = ""
    claude_bin: str = ""
    opencode_bin: str = ""
    agy_bin: str = ""
    codex_baseline: set[int] = field(default_factory=set)
    claude_root: Path | None = None
    claude_switched: bool = False
    # The explicit override the store was read through, None for the host's selection file.
    claude_pointer: Path | None = None
    kickoff: str = ""
    wt: Path = Path()
    claude_wt: Path = Path()
    grants: list[str] = field(default_factory=list)
    # Chosen once with the grants, so later commands cannot follow a switched vault link.
    vault: Path | None = None
    session_id: str = ""
    line: str = ""
    open_attempted: bool = False

    @property
    def directory(self) -> bool:
        return self.directory_requested or not self.repo_arg

    @property
    def codex_home(self) -> Path:
        return self.codex_root if self.codex_root is not None else codex_home()

    @property
    def codex_bin(self) -> Path:
        return Path.home() / CODEX_BINARY

    @property
    def state_dir(self) -> Path:
        return Path(
            os.environ.get("PLOT_SESSION_STATE_DIR") or main_checkout() / "tmp/plot-session"
        )

    @property
    def kickoff_file(self) -> Path:
        return self.state_dir / f"{self.name}.md"

    @property
    def command_file(self) -> Path:
        return self.state_dir / f"{self.name}.command"

    @property
    def orca_file(self) -> Path:
        return self.state_dir / f"{self.name}.orca"

    @property
    def run_file(self) -> Path:
        """The task inbox Run, kept through closure so the successor reads the same mail."""
        return self.state_dir / f"{self.name}.run"

    @property
    def tier_file(self) -> Path:
        """The tier of a delivered launch, kept after the workspace for the weekly measurement."""
        return self.state_dir / f"{self.name}.tier"

    @property
    def orca_workspace(self) -> Path:
        """A directory session is its own Orca folder, resolved as Orca lists its tabs."""
        return self.claude_wt if self.directory else self.wt

    @property
    def terminal_line(self) -> str:
        """A one-key shell startup question consumes the space before Orca types the command."""
        return f" /bin/zsh -l {shq(str(self.command_file))}"

    @property
    def claude_config(self) -> Path:
        return (
            self.claude_root / ".claude.json" if self.claude_root else Path.home() / ".claude.json"
        )

    @property
    def claude_projects(self) -> Path:
        return (
            self.claude_root / "projects" if self.claude_root else Path.home() / ".claude/projects"
        )
