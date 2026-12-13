import json
import os
from pathlib import Path
import subprocess
import sys

from slopmeister import paths
from slopmeister.workstation import doctor, manifest, orca, tools
from tests.support.fakes import fake_binary
from tests.support.in_process import run_cli
from tests.support.orca_runtime import profile

ROOT = Path(__file__).resolve().parents[2]
APPLET = ".vault-git/VaultCommit.app"
ORCA_STORE = orca.NAME
MAC_BUNDLE = "Backups/vault-history-mac.bundle"
BUILD = 'while [ $# -gt 0 ]; do [ "$1" = -o ] && { mkdir -p "$2"; exit 0; }; shift; done; exit 1'
AGENT_TOOLS = ("gh", "glab", "claude", "codex", "agy", "tailscale")


def machine(tmp_path: Path, bots: tuple[str, ...] = manifest.BOT_NAMES) -> tuple[Path, Path]:
    home, bin_dir = tmp_path / "home", tmp_path / "bin"
    home.mkdir()
    for name in bots:
        (home / manifest.BOTS / name).mkdir(parents=True)
        (home / manifest.BOTS / name / manifest.BOT_RECORD).write_text("{}\n")
    fake_binary(
        bin_dir,
        "launchctl",
        f'echo "$*" >> {tmp_path}/launchctl.log\n[ "$1" = print ] && exit 113\nexit 0',
    )
    fake_binary(bin_dir, "osacompile", BUILD)
    for name in ("systemctl", "loginctl"):
        fake_binary(bin_dir, name, f'echo "{name} $*" >> {tmp_path}/service.log')
    fake_binary(
        bin_dir,
        "orca",
        "printf '%s\\n' "
        '\'{"ok":true,"result":{"app":{"running":false},"runtime":{"reachable":false}}}\'',
    )
    # The doctor probes these. A real one on /usr/bin would reach the host's own login.
    for name in ("gh", "glab", "codex", "agy", "docker"):
        fake_binary(bin_dir, name, "exit 0")
    fake_binary(bin_dir, "rclone", "printf 'drive:\\n'")
    fake_binary(bin_dir, "claude", "printf '{\"loggedIn\": true}\\n'")
    fake_binary(bin_dir, "tailscale", 'printf \'{"BackendState": "Running"}\\n\'')
    fake_binary(home / ".local/bin", "codex", "exit 0")
    # Orca already holds the managed settings, so an install sends nothing to its runtime.
    profile(home, orca._wanted())
    (bin_dir / "python3").symlink_to(sys.executable)
    return home, bin_dir


def workstation(
    home: Path,
    bin_dir: Path,
    *args: str,
    checkout: Path = ROOT,
    via_subprocess: bool = False,
    **extra_env: str,
) -> subprocess.CompletedProcess[str]:
    env = {
        **{
            k: v
            for k, v in os.environ.items()
            if k not in ("CLAUDE_CONFIG_DIR", "CODEX_HOME") and not k.startswith("ORCA_CLAUDE_")
        },
        "HOME": str(home),
        "PATH": f"{bin_dir}:/usr/bin:/bin",
        "PLOT_SESSION_ORCA": str(bin_dir / "orca"),
        "SLOPMEISTER_PLATFORM": "darwin",
        **extra_env,
    }
    if not via_subprocess and checkout == ROOT:
        return run_cli(["workstation", *args], env=env)
    command = [str(checkout / "bin/slopmeister"), "workstation", *args]
    return subprocess.run(command, capture_output=True, text=True, env=env, check=False)


# These read fixed system paths or the free space of the volume the scratch home sits on,
# which no scratch home can stand in for, the unit tests own them.
HOST_BOUND = {"sleep-guard", "service-actions", "tool:python3.14", "disk", "agent-browser"}
RUNNING = "printf 'state = running\\n'"
ORCA_UP = (
    "case \"$1\" in status) printf '%s\\n' "
    '\'{"ok":true,"result":{"app":{"running":true},"runtime":{"reachable":true}}}\';; '
    'agent) printf \'%s\\n\' \'{"ok":true,"result":{"enabled":true,"statuses":['
    '{"agent":"claude","state":"installed","managedHooksPresent":true},'
    '{"agent":"codex","state":"installed","managedHooksPresent":true}]}}\';; esac'
)


def healthy(tmp_path: Path, platform: str = "darwin") -> tuple[Path, Path]:
    home, bin_dir = machine(tmp_path)
    (home / manifest.VAULT_REPOSITORY).mkdir(parents=True)
    (home / manifest.VAULT_REPOSITORY / "HEAD").write_text("ref: refs/heads/main\n")
    install = workstation(home, bin_dir, "install", "--all", SLOPMEISTER_PLATFORM=platform)
    assert install.returncode == 0
    vault = home / paths.DEFAULT_VAULT
    (vault / "_system").mkdir(parents=True)
    (vault / "note.md").write_text("# note\n")
    if platform == "darwin":
        host_file = home / paths.HOST_ALIAS
        host_file.parent.mkdir(parents=True, exist_ok=True)
        host_file.write_text("mac\n")
    bundle = vault.parent / (MAC_BUNDLE if platform == "darwin" else doctor.BUNDLE)
    bundle.parent.mkdir()
    bundle.write_bytes(b"bundle")
    for spec in tools.checked(platform):
        if (
            spec.binary
            and spec.id not in ("git", "python3.14")
            and not (bin_dir / spec.binary).exists()
        ):
            fake_binary(bin_dir, spec.binary, "exit 0")
    opencode_cfg = home / ".config/opencode/opencode.json"
    opencode_cfg.parent.mkdir(parents=True, exist_ok=True)
    opencode_cfg.write_text("{}\n")
    if platform == "darwin":
        (home / "Library/CloudStorage/GoogleDrive-fixture").mkdir(parents=True, exist_ok=True)
    fake_binary(bin_dir, "launchctl", RUNNING)
    fake_binary(bin_dir, "orca", ORCA_UP)
    prerequisites(home, bin_dir)
    return home, bin_dir


def prerequisites(home: Path, bin_dir: Path) -> None:
    """The per-machine prerequisites the doctor reads, present and private."""
    (home / ".gitconfig").write_text(
        "[user]\n\tname = Test\n\temail = test@example.invalid\n\tsigningkey = TESTKEY\n"
        "[commit]\n\tgpgsign = true\n"
    )
    fake_binary(bin_dir, "gpg", "exit 0")
    fake_binary(bin_dir, "pmset", "printf 'AC Power:\\n sleep 0\\n'")
    folder = home / ".config/slopmeister/op"
    folder.mkdir(parents=True)
    folder.chmod(0o700)
    for name in ("tier-one.token", "tier-two.token", "tiers.json", "home-assistant.json"):
        (folder / name).write_text("fixture\n")
        (folder / name).chmod(0o600)
    reader = "Library/Application Support/orca/plugins/ellebam.context-meter/1/src/reader.mjs"
    (home / reader).parent.mkdir(parents=True, exist_ok=True)
    (home / reader).touch()


def results(
    home: Path, bin_dir: Path, platform: str = "darwin", *, via_subprocess: bool = False
) -> dict[str, dict]:
    run = workstation(
        home, bin_dir, "doctor", via_subprocess=via_subprocess, SLOPMEISTER_PLATFORM=platform
    )
    assert run.returncode == 0, run.stderr
    found = json.loads(run.stdout)
    assert all(set(item) == {"name", "status", "evidence", "fix"} for item in found)
    assert all(item["evidence"] and item["fix"] for item in found)
    return {item["name"]: item for item in found}
