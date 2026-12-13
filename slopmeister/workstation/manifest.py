"""What the home install places on this machine, and the bytes each entry should hold.

Both tools' global instruction files come from dist/ and are written in the same run, so
Claude Code and Codex are never on different revisions. Mixed-owned configuration and global
restriction files use the selective installers beside these whole-file entries.
"""

from dataclasses import dataclass
import os
from pathlib import Path
from xml.sax.saxutils import escape

from slopmeister import paths
from slopmeister.paths import ROOT
from slopmeister.render.bots import NAMES as BOT_NAMES
from slopmeister.workstation import agy_hooks, bot_reads, checkout, codex_hooks, orca, rules

EXEC = "exec"
# A service is reloaded on install, a launchd job on the Mac and a systemd user unit on Linux.
RELOAD = "reload"
VAULT_REPOSITORY = ".vault-git/obsidian.git"
OP_LIBRARY = ".local/lib/slopmeister-op"
CODEX_CONFIG = ".codex/config.toml"
HOOK_RUNTIME = (
    ".local/bin/slopmeister-prompt",
    *(
        f"{OP_LIBRARY}/slopmeister/session/{module}.py"
        for module in ("memory_guard", "prompt_record", "launch_identity")
    ),
)
# The phone's entry point is reloaded on install like the vault job. Its restart ends only the
# server's own phone sessions, never a worker, and the service manager starts it again,
# see docs/phone-access.md.
CLAUDE_LABEL = "local.claude-remote-control"
CLAUDE_UNIT = "claude-remote-control"
VAULT_LABEL = "local.vault-commit"
# Starts a glean session every Sunday evening after the week's cut, see src/skills/glean/SKILL.md.
GLEAN_LABEL = "local.glean"
# Starts the dependency update sessions every Monday morning, see docs/launcher.md.
WEEKLY_LABEL = "local.weekly"
# Per-host context metering and verified redispatch every 120s, see docs/host-meter.md.
HOST_METER_LABEL = "local.host-meter"
HOST_METER_UNIT = "slopmeister-host-meter"
# On Linux the two Drive sync runs and the scheduled vault commit each have a timer.
VAULT_SYNC, DOCUMENTS_SYNC, VAULT_SWEEP = "drive-sync-vault", "drive-sync-documents", "vault-commit"
TIMERS = (VAULT_SYNC, DOCUMENTS_SYNC, VAULT_SWEEP)
SYNC_COMMAND = ".local/bin/slopmeister-drive-sync"
# Built once and never rebuilt, a rebuild is a new binary and macOS revokes its file-access
# consent, see docs/vault-history-macos.md.
APPLET = ".vault-git/VaultCommit.app"
APPLET_SCRIPT = (
    'do shell script "/bin/bash " & quoted form of (POSIX path of (path to home folder)) '
    '& ".vault-git/bin/vault-commit.sh"'
)


@dataclass(frozen=True)
class Entry:
    source: str
    destination: str
    flag: str = ""

    @property
    def template(self) -> bool:
        return self.source.endswith(".tmpl")

    def expected(self, home: Path, root: Path = ROOT) -> bytes:
        """The source bytes, with $HOME substituted in a template the way launchd needs it."""
        data = (root / self.source).read_bytes()
        if self.destination in METER_ENTRIES and self.template:
            return data.replace(b"$HOME", escape(str(home)).encode())
        return data.replace(b"$HOME", str(home).encode()) if self.template else data

    @property
    def needs_vault_repository(self) -> bool:
        return self.destination.startswith(VAULT_REPOSITORY + "/")


def _agent(label: str, flag: str) -> Entry:
    return Entry(
        f"plots/home/launchd/{label}.plist.tmpl", f"Library/LaunchAgents/{label}.plist", flag
    )


def _unit(name: str, flag: str = "") -> Entry:
    return Entry(f"plots/home/systemd/{name}", f".config/systemd/user/{name}", flag)


BOTS = ".orca/bots"
BOT_RECORD = "bot.json"
BOT_SETTINGS = "dist/claude/bots/bot-settings.json.tmpl"


def _bot_settings(name: str) -> str:
    own = f"dist/claude/bots/{name}/settings.json.tmpl"
    return own if (ROOT / own).is_file() else BOT_SETTINGS


COMMON = (
    Entry("dist/claude/CLAUDE.md", ".claude/CLAUDE.md"),
    Entry("dist/codex/AGENTS.md", ".codex/AGENTS.md"),
    # agy reads the same global rules from its own home folder, see docs/agy.md.
    Entry("dist/codex/AGENTS.md", ".gemini/AGENTS.md"),
    Entry("plots/home/claude/skill-tracker-hook.sh", ".claude/skill-tracker-hook.sh", EXEC),
    Entry(
        "plots/home/claude/skill-tracker-tool-hook.sh", ".claude/skill-tracker-tool-hook.sh", EXEC
    ),
    Entry("plots/home/claude/statusline-command.sh", ".claude/statusline-command.sh", EXEC),
    Entry("plots/home/claude/notes-after-compaction.sh", ".claude/notes-after-compaction.sh", EXEC),
    Entry("plots/home/claude/bot-housekeeping-hook.sh", ".claude/bot-housekeeping-hook.sh", EXEC),
    Entry("plots/vault/bin/vaultgit", ".vault-git/bin/vaultgit", EXEC),
    Entry("plots/vault/bin/vault-lock.py", ".vault-git/bin/vault-lock.py", EXEC),
    Entry("plots/vault/bin/slopmeister-vault", ".vault-git/bin/slopmeister-vault", EXEC),
    # The same launcher on PATH, because the instructions and the tools' allow rules name the
    # bare command. It resolves the runtime through $HOME, so the copy needs no wrapper.
    Entry("plots/vault/bin/slopmeister-vault", ".local/bin/slopmeister-vault", EXEC),
    Entry("plots/vault/bin/vault-commit.sh", ".vault-git/bin/vault-commit.sh", EXEC),
    # Slopmeister's op, first on PATH because the dotfiles put ~/.local/bin first in every shell.
    # It picks the tier of a marked session's op run, see docs/1password-access.md.
    Entry("plots/home/bin/op", ".local/bin/op", EXEC),
    # The permission prompt notice of both tools, outside either tool's folder. It uses the op
    # library, see slopmeister/session/prompt_record.py.
    Entry("plots/home/bin/slopmeister-prompt", ".local/bin/slopmeister-prompt", EXEC),
    Entry("slopmeister/__init__.py", f"{OP_LIBRARY}/slopmeister/__init__.py"),
    Entry("slopmeister/session/__init__.py", f"{OP_LIBRARY}/slopmeister/session/__init__.py"),
    Entry(
        "slopmeister/session/launch_identity.py",
        f"{OP_LIBRARY}/slopmeister/session/launch_identity.py",
    ),
    Entry("slopmeister/session/secret_run.py", f"{OP_LIBRARY}/slopmeister/session/secret_run.py"),
    Entry(
        "slopmeister/session/prompt_record.py",
        f"{OP_LIBRARY}/slopmeister/session/prompt_record.py",
    ),
    Entry(
        "slopmeister/session/prompt_signal.py",
        f"{OP_LIBRARY}/slopmeister/session/prompt_signal.py",
    ),
    Entry(
        "slopmeister/session/memory_guard.py",
        f"{OP_LIBRARY}/slopmeister/session/memory_guard.py",
    ),
    Entry("slopmeister/session/agy_guard.py", f"{OP_LIBRARY}/slopmeister/session/agy_guard.py"),
    Entry(
        "slopmeister/session/secret_metadata.py",
        f"{OP_LIBRARY}/slopmeister/session/secret_metadata.py",
    ),
    Entry("slopmeister/session/secret_env.py", f"{OP_LIBRARY}/slopmeister/session/secret_env.py"),
    Entry("slopmeister/session/secret_tier.py", f"{OP_LIBRARY}/slopmeister/session/secret_tier.py"),
    Entry(
        "slopmeister/session/secret_approval.py",
        f"{OP_LIBRARY}/slopmeister/session/secret_approval.py",
    ),
    Entry("slopmeister/vault/runtime/__init__.py", ".vault-git/lib/slopmeister_vault/__init__.py"),
    Entry("slopmeister/vault/runtime/__main__.py", ".vault-git/lib/slopmeister_vault/__main__.py"),
    Entry(
        "slopmeister/vault/runtime/repository.py",
        ".vault-git/lib/slopmeister_vault/repository.py",
    ),
    Entry(
        "slopmeister/vault/runtime/initialization.py",
        ".vault-git/lib/slopmeister_vault/initialization.py",
    ),
    Entry("slopmeister/vault/runtime/links.py", ".vault-git/lib/slopmeister_vault/links.py"),
    Entry(
        "slopmeister/vault/runtime/environment.py",
        ".vault-git/lib/slopmeister_vault/environment.py",
    ),
    Entry("slopmeister/vault/runtime/lint.py", ".vault-git/lib/slopmeister_vault/lint.py"),
    Entry(
        "slopmeister/vault/runtime/conflicts.py",
        ".vault-git/lib/slopmeister_vault/conflicts.py",
    ),
    Entry("slopmeister/vault/runtime/obsidian.py", ".vault-git/lib/slopmeister_vault/obsidian.py"),
    Entry("slopmeister/vault/runtime/exclude", ".vault-git/lib/slopmeister_vault/exclude"),
    Entry("slopmeister/vault/runtime/exclude", f"{VAULT_REPOSITORY}/info/exclude"),
    # The Orca bots. Orca creates each folder first, see docs/orca.md#bots.
    *(Entry(f"dist/orca/bots/{name}/SOUL.md", f"{BOTS}/{name}/SOUL.md") for name in BOT_NAMES),
    # A bot with read service actions has its own settings that allow them, docs/service-actions.md.
    *(Entry(_bot_settings(name), f"{BOTS}/{name}/.claude/settings.json") for name in BOT_NAMES),
)
# The Mac runs the vault job through launchd and an applet, and Google's client does its sync.
SERVICES = {
    "darwin": (
        _agent(HOST_METER_LABEL, RELOAD),
        _agent(VAULT_LABEL, RELOAD),
        _agent(CLAUDE_LABEL, RELOAD),
        Entry("plots/home/launchd/weekly.py", ".local/bin/slopmeister-weekly", EXEC),
        _agent(GLEAN_LABEL, RELOAD),
        _agent(WEEKLY_LABEL, RELOAD),
    ),
    "linux": (
        Entry(
            f"plots/home/systemd/{CLAUDE_UNIT}.service",
            f".config/systemd/user/{CLAUDE_UNIT}.service",
            RELOAD,
        ),
        Entry("plots/home/drive/drive-sync.sh", SYNC_COMMAND, EXEC),
        # A timer starts its service, so only the timer is enabled, after the service exists.
        *(_unit(f"{name}.service") for name in TIMERS),
        *(_unit(f"{name}.timer", RELOAD) for name in TIMERS),
        _unit(f"{HOST_METER_UNIT}.service"),
        _unit(f"{HOST_METER_UNIT}.timer", RELOAD),
    ),
}


METER_ENTRIES = {
    f"Library/LaunchAgents/{HOST_METER_LABEL}.plist",
    f".config/systemd/user/{HOST_METER_UNIT}.service",
    f".config/systemd/user/{HOST_METER_UNIT}.timer",
}


def meter_configured(home: Path) -> bool:
    return any(os.path.lexists(home / name) for name in METER_ENTRIES.intersection(names()))


def entries() -> tuple[Entry, ...]:
    return (*COMMON, *SERVICES[paths.platform()])


def mac_only() -> tuple[str, ...]:
    """Orca's managed settings and the applet, which have their own installers."""
    return (orca.NAME, APPLET) if paths.platform() == "darwin" else ()


def names() -> tuple[str, ...]:
    return (
        checkout.NAME,
        *(entry.destination for entry in entries()),
        CODEX_CONFIG,
        codex_hooks.NAME,
        agy_hooks.NAME,
        *rules.NAMES,
        *bot_reads.names(),
        *mac_only(),
    )


def groups() -> dict[str, tuple[str, ...]]:
    """Named install groups partitioning non-opt-in entries in `names()` cleanly."""
    all_names = names()
    policy = (CODEX_CONFIG, codex_hooks.NAME, agy_hooks.NAME, *rules.NAMES)
    bots = (
        *(entry.destination for entry in entries() if entry.destination.startswith(f"{BOTS}/")),
        *bot_reads.names(),
    )
    orca_group = (orca.NAME,) if paths.platform() == "darwin" else ()
    service_entries = (
        ".vault-git/bin/vault-commit.sh",
        f"{VAULT_REPOSITORY}/info/exclude",
        *(
            entry.destination
            for entry in SERVICES[paths.platform()]
            if entry.destination not in METER_ENTRIES
        ),
        *((APPLET,) if paths.platform() == "darwin" else ()),
    )
    assigned = set(policy) | set(bots) | set(orca_group) | set(service_entries) | METER_ENTRIES
    core = tuple(name for name in all_names if name not in assigned)
    found = {"core": core, "policy": policy, "bots": bots, "services": service_entries}
    if orca_group:
        found["orca"] = orca_group
    return found
