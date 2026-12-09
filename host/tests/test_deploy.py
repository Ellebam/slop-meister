"""Only reviewed deployment inputs may reach the privileged playbook runner."""

import json
import os
from pathlib import Path
import shutil
import subprocess

import pytest

from tests.support.repos import git, scratch_repo

ROOT = Path(__file__).resolve().parents[2]
PANEL = "host/home-assistant/config/www/secret-approval.js"
ROLE = "host/ansible/roles/home_assistant/tasks/deploy.yml"
PAYLOADS = (
    PANEL,
    ROLE,
    "pyproject.toml",
    "uv.lock",
    "bin/slopmeister",
    "slopmeister/__init__.py",
    "slopmeister/session/__init__.py",
    "slopmeister/session/bloom.py",
    "slopmeister/session/bloom_storage.py",
    "slopmeister/session/git_environment.py",
    "slopmeister/session/remote_ssh.py",
    "slopmeister/session/launch_identity.py",
    "host/ikarus/server.mjs",
)
HOSTS_READER = "slopmeister/session/hosts.py"
BOARD_PAYLOADS = (
    "slopmeister/session/board.py",
    "slopmeister/session/board_actions.py",
    "slopmeister/session/board_service.py",
    "slopmeister/session/board_store.py",
    "slopmeister/session/board_style.py",
    "slopmeister/session/board_web.py",
    "slopmeister/session/hosts.py",
)
UV = """#!/usr/bin/env python3
import json, os, pathlib, subprocess, sys, time
args = sys.argv[1:]
with open(os.environ["DEPLOY_LOG"], "a") as log:
    log.write(json.dumps(args) + "\\n")
if args[0] == "export":
    pathlib.Path(args[args.index("--output-file") + 1]).write_text("# synthetic requirements\\n")
else:
    assert "ansible-playbook" in args
    if args[-1].endswith("home-assistant.yml"):
        payload = next((json.loads(a) for a in args if a.startswith("{")), {})
        assert "home_assistant_service_dir" in payload, "runner did not receive reviewed archive"
        root = pathlib.Path(payload["home_assistant_service_dir"])
        files = {
            p.relative_to(root).as_posix(): p.read_text()
            for p in root.rglob("*") if p.is_file()
        }
        record = {
            "root": str(root), "files": files,
            "mode": root.parent.parent.stat().st_mode & 0o777,
        }
        pathlib.Path(os.environ["DEPLOY_LOG"] + ".payload").write_text(json.dumps(record))
    if args[-1].endswith(("decision-board.yml", "ikarus.yml")):
        inventory = pathlib.Path(args[args.index("-i") + 1])
        pathlib.Path(os.environ["DEPLOY_LOG"] + ".inventory").write_bytes(inventory.read_bytes())
        payload = next(json.loads(a) for a in args if a.startswith("{"))
        alias = payload.get("decision_board_host") or payload["ikarus_target"]
        archive = pathlib.Path(payload.get("decision_board_archive") or payload["ikarus_archive"])
        # The real loader of -e @file shows which settings Ansible reads.
        from ansible.parsing.dataloader import DataLoader
        settings = DataLoader().load_from_file(next(a[1:] for a in args if a.startswith("@")))
        record = {"payload": payload, "archive": archive.is_file(), "settings": settings}
        pathlib.Path(os.environ["DEPLOY_LOG"] + ".payload").write_text(json.dumps(record))
        # The real inventory reader shows the destination Ansible resolves for the target.
        resolved = subprocess.run(
            ["ansible-inventory", "-i", str(inventory), "--host", alias],
            capture_output=True, text=True, check=True,
        )
        mismatch = os.environ.get("ANSIBLE_HOST_PATTERN_MISMATCH")
        record = {"host": json.loads(resolved.stdout), "mismatch": mismatch}
        pathlib.Path(os.environ["DEPLOY_LOG"] + ".resolved").write_text(json.dumps(record))
    print("ANSIBLE_STANDIN_REACHED")
    if os.environ.get("DEPLOY_READY"):
        pathlib.Path(os.environ["DEPLOY_READY"]).write_text("ready")
        time.sleep(5)
    sys.exit(int(os.environ.get("DEPLOY_EXIT", "0")))
"""


@pytest.fixture
def deployment(tmp_path, monkeypatch):
    # The outer host:test task exports empty defaults that would override child CLI inputs.
    for name in ("HOST_INVENTORY", "HOST_SETTINGS", "HOST_REVISION"):
        monkeypatch.delenv(name, raising=False)
    repo = scratch_repo(tmp_path / "repo")
    for name in (*PAYLOADS, *BOARD_PAYLOADS):
        path = repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("reviewed fixture\n")
    hosts_file(tmp_path, {"agent-host": {}})
    (tmp_path / "settings.yml").write_text("{}\n")
    (tmp_path / "settings.yml").chmod(0o600)
    (repo / "taskfiles").mkdir()
    # The board and Ikarus deployments run the reviewed hosts reader on their inventory.
    for name in (HOSTS_READER, "taskfiles/host.yml", "host/deploy.sh", "host/.gitignore"):
        shutil.copy2(ROOT / name, repo / name)
    (repo / "Taskfile.yml").write_text("version: '3'\nincludes:\n  host: taskfiles/host.yml\n")
    git(repo, "add", ".")
    git(repo, "commit", "-qm", "Review deployment inputs")
    binary = tmp_path / "bin"
    binary.mkdir()
    (binary / "uv").write_text(UV)
    (binary / "uv").chmod(0o755)
    monkeypatch.setenv("PATH", f"{binary}:{os.environ['PATH']}")
    log = tmp_path / "runner.jsonl"
    monkeypatch.setenv("DEPLOY_LOG", str(log))
    return repo, git(repo, "rev-parse", "HEAD").strip(), log


def hosts_file(directory, board, mode=0o600):
    path = directory / "hosts.json"
    groups = {"board": {"hosts": board}, "ikarus": {"hosts": board}}
    path.write_text(json.dumps({"all": {"children": groups}}))
    path.chmod(mode)


def deploy(subject, target, inventory=None, settings=None):
    repo, revision, _ = subject
    return subprocess.run(
        [
            "task",
            f"host:{target}:deploy",
            f"HOST_INVENTORY={inventory or repo.parent / 'hosts.json'}",
            f"HOST_SETTINGS={settings or repo.parent / 'settings.yml'}",
            f"HOST_REVISION={revision}",
        ],
        cwd=repo,
        env={**os.environ, "NO_COLOR": "1"},
        capture_output=True,
        text=True,
        check=False,
        timeout=15,
    )


@pytest.mark.parametrize("target", ["ha", "grove", "board", "ikarus"])
def test_reviewed_deployment_reaches_only_the_stand_in(deployment, target):
    result = deploy(deployment, target)
    assert result.returncode == 0, result.stdout + result.stderr
    assert "ANSIBLE_STANDIN_REACHED" in result.stdout
    calls = [json.loads(line) for line in deployment[2].read_text().splitlines()]
    assert sum("ansible-playbook" in call for call in calls) == 1


@pytest.mark.parametrize("target", ["ha", "grove", "board", "ikarus"])
@pytest.mark.parametrize(
    ("path", "change"),
    [
        pytest.param(PANEL, "worktree", id="panel"),
        pytest.param(ROLE, "worktree", id="role"),
        pytest.param(PANEL, "staged", id="staged"),
        pytest.param(PANEL, "index-only", id="index-only"),
        pytest.param(ROLE, "deleted", id="deleted"),
        pytest.param(
            "host/ansible/roles/home_assistant/library/unreviewed.py", "untracked", id="plugin"
        ),
        pytest.param(
            "host/ansible/roles/home_assistant/templates/unreviewed.j2", "untracked", id="template"
        ),
        pytest.param("Taskfile.yml", "worktree", id="root-taskfile"),
        pytest.param("pyproject.toml", "worktree", id="project"),
        pytest.param("uv.lock", "worktree", id="lock"),
        pytest.param("uv.toml", "untracked", id="uv-config"),
        pytest.param(".python-version", "untracked", id="python-version"),
    ],
)
def test_unreviewed_inputs_refuse_before_any_runner(deployment, target, path, change):
    file = deployment[0] / path
    original = file.read_text() if file.exists() else ""
    if change == "deleted":
        file.unlink()
    else:
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(original + "# unreviewed\n")
    if change in {"staged", "index-only"}:
        git(deployment[0], "add", path)
    if change == "index-only":
        file.write_text(original)
    result = deploy(deployment, target)
    assert result.returncode != 0
    assert any(
        line.startswith("Host deployment inputs must match HOST_REVISION")
        for line in (result.stdout + result.stderr).splitlines()
    )
    assert not deployment[2].exists()


@pytest.mark.parametrize(
    ("board", "mode", "reason"),
    [
        pytest.param({"agent-host": {}, "second": {}}, 0o600, "must name one machine", id="two"),
        pytest.param({"agent-host": {}}, 0o660, "another account can write it", id="writable"),
        pytest.param({}, 0o600, "names no machine for board", id="none"),
    ],
)
def test_board_refuses_a_hosts_file_its_clients_would_refuse_before_any_runner(
    deployment, board, mode, reason
):
    """The play becomes root on every machine of the group, so the file is checked as a client."""
    hosts_file(deployment[0].parent, board, mode)
    result = deploy(deployment, "board")
    assert result.returncode != 0 and reason in result.stderr, result.stdout + result.stderr
    assert not deployment[2].exists()
    assert not list((deployment[0] / "host/.scratch").glob("board.*"))
    assert not list(deployment[0].parent.glob(".board-hosts.*"))


@pytest.mark.parametrize("target", ["ha", "grove", "board", "ikarus"])
@pytest.mark.parametrize("folder", ["playbooks/group_vars/all", "roles/decision_board/vars/main"])
def test_ignored_variable_file_ansible_loads_blocks(deployment, target, folder):
    """Bug: Ansible loaded a variable file Git ignores, outside the reviewed revision."""
    repo = deployment[0]
    shutil.copy2(ROOT / ".gitignore", repo / ".gitignore")
    extra = repo / "host/ansible" / folder / "settings.local.json"
    extra.parent.mkdir(parents=True)
    extra.write_text('{"ansible_host": "192.0.2.9"}\n')
    result = deploy(deployment, target)
    assert result.returncode != 0 and "untracked input found" in result.stderr
    assert not deployment[2].exists()


def test_board_play_fails_where_ansible_cannot_parse_the_hosts_file(deployment):
    """Bug: Ansible ignored a file it could not parse and became root on the controller."""
    hosts = deployment[0].parent / "hosts.json"
    groups = {"other": {"hosts": ["x"]}, "board": {"hosts": {"localhost": {}}}}
    hosts.write_text(json.dumps({"all": {"children": groups}}))
    result = deploy(deployment, "board")
    assert result.returncode != 0, result.stdout + result.stderr
    assert "ANSIBLE_STANDIN_REACHED" not in result.stdout


def test_board_play_receives_an_archive_path_with_a_space_whole(deployment):
    """Bug: Ansible split key=value extra variables at the space and checked the wrong archive."""
    repo, revision, log = deployment
    moved = repo.parent / "check out"
    repo.rename(moved)
    result = deploy((moved, revision, log), "board")
    assert result.returncode == 0, result.stdout + result.stderr
    record = json.loads(Path(str(log) + ".payload").read_text())
    assert record["payload"]["decision_board_archive"].startswith(f"{moved}/host/.scratch/")
    assert record["archive"]


def test_board_play_targets_the_machine_its_clients_read_from_the_checked_bytes(deployment):
    """Bug: Ansible became root on a second machine, or reread a file changed after the check."""
    checked = (deployment[0].parent / "hosts.json").read_bytes()
    result = deploy(deployment, "board")
    assert result.returncode == 0, result.stdout + result.stderr
    [call] = [json.loads(line) for line in deployment[2].read_text().splitlines()]
    assert json.loads(call[-2])["decision_board_host"] == "agent-host"
    assert call[call.index("-i") + 1] != str(deployment[0].parent / "hosts.json")
    assert Path(str(deployment[2]) + ".inventory").read_bytes() == checked
    assert not list((deployment[0] / "host/.scratch").glob("board.*"))
    assert not list(deployment[0].parent.glob(".board-hosts.*"))


def test_board_play_keeps_the_machine_address_beside_the_hosts_file(deployment):
    """Bug: a copy elsewhere lost host_vars, so Ansible connected to the bare alias instead."""
    variables = deployment[0].parent / "host_vars"
    variables.mkdir(mode=0o700)
    (variables / "agent-host.yml").write_text("ansible_host: node.example.invalid\n")
    (variables / "agent-host.yml").chmod(0o600)
    result = deploy(deployment, "board")
    assert result.returncode == 0, result.stdout + result.stderr
    resolved = json.loads(Path(str(deployment[2]) + ".resolved").read_text())
    assert resolved["host"]["ansible_host"] == "node.example.invalid"
    assert resolved["mismatch"] == "error"


@pytest.mark.parametrize(
    "writable",
    ["folder", "host_vars", "host_vars/agent-host.yml", "settings.yml", "linked", "two links"],
)
def test_board_refuses_machine_variables_another_account_can_write(deployment, writable):
    """Ansible reads these for the root play, so another writer could choose the machine."""
    folder = deployment[0].parent
    (folder / "host_vars").mkdir(mode=0o700)
    variables = folder / "host_vars/agent-host.yml"
    if writable == "linked":
        # The link and its folder are safe, but another account could replace its target.
        (folder / "elsewhere").mkdir(mode=0o700)
        variables.symlink_to(folder / "elsewhere/agent-host.yml")
        variables = folder / "elsewhere/agent-host.yml"
    if writable == "two links":
        # Only the folder of the middle link is unsafe, so its owner could point it elsewhere.
        (folder / "middle").mkdir(mode=0o700)
        (folder / "elsewhere").mkdir(mode=0o700)
        variables.symlink_to(folder / "middle/agent-host.yml")
        (folder / "middle/agent-host.yml").symlink_to(folder / "elsewhere/agent-host.yml")
        variables = folder / "elsewhere/agent-host.yml"
    variables.write_text("ansible_host: node.example.invalid\n")
    variables.chmod(0o600)
    named = {"folder": folder, "linked": folder / "elsewhere", "two links": folder / "middle"}
    unsafe = named.get(writable, folder / writable)
    unsafe.chmod(unsafe.stat().st_mode | 0o002)
    result = deploy(deployment, "board")
    assert result.returncode != 0, result.stdout + result.stderr
    assert f"another account can write {unsafe}" in result.stderr
    assert not deployment[2].exists()
    assert not list(folder.glob(".board-hosts.*"))


def test_board_refuses_a_variables_link_whose_missing_target_another_account_controls(deployment):
    """Bug: os.walk skipped the dangling link, so another account could add variables later."""
    folder = deployment[0].parent
    (folder / "elsewhere").mkdir(mode=0o700)
    (folder / "host_vars").symlink_to(folder / "elsewhere/host_vars")
    (folder / "elsewhere").chmod(0o702)
    result = deploy(deployment, "board")
    assert result.returncode != 0, result.stdout + result.stderr
    assert f"another account can write {folder / 'elsewhere'}" in result.stderr
    assert not deployment[2].exists()


def test_board_keeps_the_checked_copy_beside_the_folder_the_kernel_opens(deployment):
    """Bug: link/.. folded by text lost the real host_vars and read settings nobody checked."""
    folder = deployment[0].parent
    deep = folder / "deep"
    (deep / "inner").mkdir(parents=True, mode=0o700)
    deep.chmod(0o700)
    (folder / "link").symlink_to(deep / "inner")
    hosts_file(deep, {"agent-host": {}})
    (deep / "host_vars").mkdir(mode=0o700)
    (deep / "host_vars/agent-host.yml").write_text("ansible_host: node.example.invalid\n")
    (deep / "host_vars/agent-host.yml").chmod(0o600)
    (deep / "settings.yml").write_text("decision_board_operator: checked\n")
    (deep / "settings.yml").chmod(0o600)
    (folder / "settings.yml").write_text("decision_board_operator: unchecked\n")
    up = folder / "link/.."
    result = deploy(deployment, "board", up / "hosts.json", up / "settings.yml")
    assert result.returncode == 0, result.stdout + result.stderr
    resolved = json.loads(Path(str(deployment[2]) + ".resolved").read_text())
    assert resolved["host"]["ansible_host"] == "node.example.invalid"
    record = json.loads(Path(str(deployment[2]) + ".payload").read_text())
    assert record["settings"] == {"decision_board_operator": "checked"}


def test_board_copies_no_settings_from_a_named_pipe(deployment):
    """Bug: the settings copy opened a named pipe and held the deploy until a writer came."""
    os.mkfifo(pipe := deployment[0].parent / "pipe.yml", 0o600)
    result = deploy(deployment, "board", settings=pipe)
    assert result.returncode != 0 and "is not a regular file" in result.stderr
    assert not deployment[2].exists()


@pytest.mark.parametrize("target", ["ha", "grove", "board", "ikarus"])
def test_ignored_scratch_and_unrelated_changes_do_not_block(deployment, target):
    repo = deployment[0]
    scratch = repo / "host/.scratch/private.txt"
    scratch.parent.mkdir(parents=True)
    scratch.write_text("synthetic private scratch\n")
    (repo / "README.md").write_text("unrelated local edit\n")
    result = deploy(deployment, target)
    assert result.returncode == 0, result.stdout + result.stderr
    assert "ANSIBLE_STANDIN_REACHED" in result.stdout
    assert scratch.read_text() == "synthetic private scratch\n"


@pytest.mark.parametrize("exit_code", [0, 17])
def test_ha_uses_reviewed_bytes_and_removes_its_archive_after_runner_exit(
    deployment, monkeypatch, exit_code
):
    repo, _, log = deployment
    with (repo / ".git/info/exclude").open("a") as stream:
        stream.write("*.pyc\nignored-payload.txt\n")
    ignored = repo / "host/home-assistant/config/__pycache__/module.pyc"
    ignored.parent.mkdir()
    ignored.write_bytes(b"unreviewed bytecode")
    extra = repo / "host/home-assistant/ignored-payload.txt"
    extra.write_text("unreviewed payload")
    monkeypatch.setenv("DEPLOY_EXIT", str(exit_code))
    result = deploy(deployment, "ha")
    assert (result.returncode == 0) == (exit_code == 0), result.stdout + result.stderr
    assert "ANSIBLE_STANDIN_REACHED" in result.stdout
    payload = json.loads(Path(str(log) + ".payload").read_text())
    assert payload["files"] == {"config/www/secret-approval.js": "reviewed fixture\n"}
    assert payload["mode"] == 0o700
    assert not Path(payload["root"]).exists()
    assert ignored.read_bytes() == b"unreviewed bytecode"
    assert extra.read_text() == "unreviewed payload"


@pytest.mark.parametrize("target", ["ha", "board", "ikarus"])
def test_archives_ignore_ambient_tar_options(deployment, monkeypatch, target):
    monkeypatch.setenv("TAR_OPTIONS", "--strip-components=1 --exclude=*")
    result = deploy(deployment, target)
    assert result.returncode == 0, result.stdout + result.stderr
    if target == "ha":
        payload = json.loads(Path(str(deployment[2]) + ".payload").read_text())
        assert payload["files"] == {"config/www/secret-approval.js": "reviewed fixture\n"}
