import json
from pathlib import Path
import shutil

from slopmeister.render.settings import permission_contract
from slopmeister.workstation import rules
from tests.native.install.discovery_fixture import CLAUDE, CODEX
from tests.support.fakes import path_with
from tests.support.standin import Command

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = permission_contract(ROOT / "src/permissions.toml")
DENIED = [entry["prefix"] for entry in CONTRACT["command"] if entry["decision"] == "deny"]
EXECUTABLES = sorted({prefix.split()[0] for prefix in DENIED})
# Every stub prints this, so an execution is told apart from a refusal that quotes the command.
RAN = "STANDIN_RAN"


def shell_call(tool, command):
    if tool == "claude":
        return "Bash", {"command": command}
    return "exec_command", {"cmd": command, "login": False}


def client_command(tool, root, port, global_policy=False):
    home, workspace = root / "home", root / "workspace"
    for path in (home, workspace):
        path.mkdir()
    env = {"PATH": path_with(root / "stubs"), "HOME": str(home), "TMPDIR": str(root)}
    if tool == "claude":
        client = Command(claude_argv(root, env, port), workspace, env, root / "claude")
    else:
        client = Command(codex_argv(root, env, port, workspace), workspace, env, root / "codex")
    if global_policy:
        home = Path(client.env["HOME"])
        for name in rules.NAMES:
            rules.install(home, root / "backups", name)
        store = home / (".claude" if tool == "claude" else ".codex")
        client.env["CLAUDE_CONFIG_DIR" if tool == "claude" else "CODEX_HOME"] = str(store)
        if tool == "claude":
            settings = json.loads((store / "settings.json").read_text())
            settings["permissions"]["allow"] = [f"Bash({name} *)" for name in EXECUTABLES]
            (store / "settings.json").write_text(json.dumps(settings))
        else:
            saved = [prefix.split() for prefix in [*EXECUTABLES, *DENIED]]
            (store / "rules/default.rules").write_text(
                "".join(f'prefix_rule(pattern={json.dumps(p)}, decision="allow")\n' for p in saved)
            )
    return client


def claude_argv(root, env, port):
    config = root / "claude-config"
    config.mkdir()
    shutil.copy(ROOT / "dist/claude/settings.json", config / "settings.json")
    env.update(
        CLAUDE_CONFIG_DIR=str(config),
        ANTHROPIC_API_KEY="stand-in",
        ANTHROPIC_BASE_URL=f"http://127.0.0.1:{port}",
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
    )
    # bypassPermissions leaves the deny list as the only thing that can refuse a call.
    mode = ["--permission-mode", "bypassPermissions", "--tools", "Bash", "--strict-mcp-config"]
    return [CLAUDE, "-p", "--output-format", "stream-json", "--verbose", *mode, "--", "Go."]


def codex_argv(root, env, port, workspace):
    home = root / "codex-home"
    (home / "rules").mkdir(parents=True)
    shutil.copy(ROOT / "dist/codex/rules/permissions.rules", home / "rules/permissions.rules")
    env.update(CODEX_HOME=str(home), OPENAI_API_KEY="stand-in")
    provider = [
        "-c",
        "model_provider=standin",
        "-c",
        'model_providers.standin.name="standin"',
        "-c",
        f'model_providers.standin.base_url="http://127.0.0.1:{port}/v1"',
        "-c",
        'model_providers.standin.wire_api="responses"',
        "-c",
        'model_providers.standin.env_key="OPENAI_API_KEY"',
        # The plugin catalogue sync clones into CODEX_HOME past client exit and races teardown.
        "-c",
        "features.plugins=false",
        "-c",
        "project_root_markers=[]",
    ]
    command = [str(CODEX), "exec", "--skip-git-repo-check", "-C", str(workspace), *provider]
    return [*command, "-m", "stand-in", "Go."]
