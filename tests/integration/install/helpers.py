"""Shared service-action fixtures for installer integration tests."""

import json
from pathlib import Path
import shutil

from slopmeister.install.service_actions import CONSUMER_FILES, ActionContext
from slopmeister.install.workspace import FIXED
from slopmeister.session.service_actions import supervisor

ROOT = Path(__file__).resolve().parents[3]


def copy_file_owner(action):
    for name in ("__init__.py", "session/__init__.py", "session/launch_identity.py"):
        target = action / "slopmeister" / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / "slopmeister" / name, target)


def profile(plot="example"):
    return dict(
        action="jira-read",
        plot=plot,
        origin="https://jira.example.invalid",
        expected_user="reader",
        account_id="A" * 26,
        vault_id="b" * 26,
        vault_name="Automation",
        pat_ref="op://Automation/JIRA_PAT/credential",
        password_ref="op://Automation/CLIENT_CERT/password",
        certificate_document="CLIENT_CERT",
        token_file="/private/credentials/service.env",
    )


def asc_profile(plot="example-app"):
    return dict(
        action="asc-read",
        plot=plot,
        account_id="A" * 26,
        vault_id="b" * 26,
        vault_name="Automation",
        token_file="/private/credentials/service.env",
        key_ref="op://Automation/ASC_KEY/notesPlain",
        key_id_ref="op://Automation/ASC_KEY/key_id",
        issuer_ref="op://Automation/ASC_KEY/issuer_id",
        app_id="1234567890",
    )


def action_context(tmp_path, actions, profile_root=None):
    return ActionContext(
        tmp_path, "example", {"service_actions": actions}, tmp_path / "session", profile_root
    )


def fixture(tmp_path):
    root = tmp_path / "slopmeister"
    (root / "src").mkdir(parents=True)
    shutil.copyfile(ROOT / "src/permissions.toml", root / "src/permissions.toml")
    source = root / "slopmeister/session/service_actions"
    source.mkdir(parents=True)
    for name in CONSUMER_FILES:
        path = (
            root / name
            if name.startswith("slopmeister/")
            else source / name.removeprefix("service_actions/")
        )
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("synthetic " + name)
    instructions = root / "src/service-actions/instructions.md"
    instructions.parent.mkdir(parents=True)
    instructions.write_text("Use only the approved action.")
    profiles = tmp_path / "profiles"
    directory = profiles / "example"
    directory.mkdir(parents=True)
    path = directory / "jira-read.json"
    path.write_text(json.dumps(profile()))
    path.chmod(0o600)
    return root, profiles, path


def selected_context(tmp_path, actions=("jira-read",)):
    root, profiles, _ = fixture(tmp_path)
    return ActionContext(
        root, "example", {"service_actions": list(actions)}, tmp_path / "session", profiles
    )


def consumer(tmp_path, monkeypatch):
    monkeypatch.setattr(supervisor, "ROOT", tmp_path)
    monkeypatch.setattr(supervisor.runtime, "require", lambda **_kwargs: None)
    data = profile()
    data["native"] = False
    token = tmp_path / "service.env"
    token.write_text("OP_SERVICE_ACCOUNT_TOKEN=ops_SYNTHETIC_CANARY\n")
    token.chmod(0o600)
    data["token_file"] = str(token)
    (tmp_path / "config.json").write_text(json.dumps(data))
    return supervisor, data, token


def unlock_deliveries(tmp_path):
    for root in tmp_path.rglob("service-actions"):
        if root.parent.name in (".codex", ".claude") and root.is_dir():
            _unlock(root)
    for root in (path for name in FIXED for path in tmp_path.rglob(name)):
        if root.parent.name == "skills" and root.parent.parent.name in (".agents", ".claude"):
            _unlock(root)


def _unlock(root):
    for path in [root, *root.rglob("*")]:
        if path.is_dir() and not path.is_symlink():
            path.chmod(0o755)


def rule_decisions(workspace: Path, prefix: str) -> tuple[str | None, str | None]:
    """The rule decision each tool holds for a command prefix in this prepared session."""
    access = json.loads((workspace / ".claude/access-settings.json").read_text())["permissions"]
    kinds = ("deny", "ask", "allow")
    claude = next((k for k in kinds if f"Bash({prefix} *)" in access.get(k, [])), None)
    pattern = f"pattern={json.dumps(prefix.split())}, "
    rules = (workspace / ".codex/rules/permissions.rules").read_text().splitlines()
    line = next((line for line in rules if pattern in line), None)
    return claude, line and line.split('decision="')[1].split('"')[0]
