"""The board's answers stay with a locked account, off the network, behind the operator's login."""

import configparser
import json
import os
from pathlib import Path
import re
import subprocess

import jinja2
import pytest
import yaml

from slopmeister.session import hosts

HOST = Path(__file__).resolve().parents[1]
ROLE = HOST / "ansible/roles/decision_board"
VALUES = {
    "decision_board_archive": "/reviewed/runtime.tar",
    "decision_board_archive_sha256": "a" * 64,
    "decision_board_operator": "operator@example.invalid",
    "decision_board_agent": "agent",
    "decision_board_orca_workspace": "/home/agent/slop-meister",
    "decision_board_web_socket": "/run/decision-board/web.sock",
    "decision_board_ikarus_origin": "",
}


def tasks():
    return yaml.safe_load((ROLE / "tasks/main.yml").read_text())


def unit(name):
    values = VALUES | {"decision_board_agent_uid": "1234"}
    text = jinja2.Template((ROLE / "templates" / f"{name}.j2").read_text()).render(**values)
    result = configparser.ConfigParser(interpolation=None)
    result.optionxform = str
    result.read_string(text)
    return result["Service"]


@pytest.mark.parametrize(
    "change,accepted",
    [
        ({}, True),
        ({"decision_board_archive_sha256": "a" * 63}, False),
        ({"decision_board_operator": "operator"}, False),
        ({"decision_board_operator": "operator@example.invalid\n"}, False),
        ({"decision_board_agent": ""}, False),
        ({"decision_board_agent": "root"}, False),
        ({"decision_board_agent": "decision-board"}, False),
        ({"decision_board_orca_workspace": ""}, False),
        ({"decision_board_https_port": 443}, True),
        ({"decision_board_https_port": "8445"}, True),
        ({"decision_board_https_port": 65536}, False),
        ({"decision_board_https_port": 0}, False),
        ({"decision_board_https_port": "84a5"}, False),
        ({"decision_board_https_port": "08445"}, False),
        ({"decision_board_https_port": "8445\n"}, False),
        ({"decision_board_web_socket": "/run/decision-board/agent.sock"}, False),
        ({"decision_board_web_socket": "/run/decision-board//agent.sock"}, False),
        ({"decision_board_web_socket": "/var/run/decision-board/agent.sock"}, False),
        ({"decision_board_web_socket": "/tmp/board-web.sock"}, False),
        ({"decision_board_web_socket": "/run/decision-board/page.sock"}, True),
        ({"decision_board_web_socket": "/run/decision-board/page.sock/"}, False),
        ({"decision_board_web_socket": "/run/decision-board/./page.sock"}, False),
        ({"decision_board_web_socket": "/run/decision-board/"}, False),
        ({"decision_board_web_socket": "/run/decision-board/."}, False),
        ({"decision_board_web_socket": "/run/decision-board/.."}, False),
        # The answer page's address reaches the settings file the board trusts.
        ({"decision_board_ikarus_origin": "https://viewer.example.ts.net:8444"}, True),
        ({"decision_board_ikarus_origin": "http://viewer.example.ts.net"}, False),
        ({"decision_board_ikarus_origin": "https://viewer.example.ts.net/"}, False),
        ({"decision_board_ikarus_origin": "https://viewer.example.ts.net\n"}, False),
        ({"decision_board_ikarus_origin": "https://a.example https://b.example"}, False),
    ],
)
def test_archive_operator_and_a_separate_agent_account_are_required(change, accepted):
    """Root or the board's own account as the agent could read or rewrite a stored answer."""
    env = jinja2.Environment(undefined=jinja2.StrictUndefined)
    env.tests["match"] = lambda value, pattern: bool(re.match(pattern, value))
    env.filters |= {"dirname": os.path.dirname, "basename": os.path.basename}
    guard = tasks()[0]["ansible.builtin.assert"]["that"]
    values = VALUES | {"decision_board_https_port": 8445} | change
    assert all(env.compile_expression(check)(**values) for check in guard) is accepted


@pytest.mark.parametrize(
    "agent,board,accepted",
    [
        ("1234", None, True),
        ("1234", "999", True),
        ("0", None, False),
        ("999", "999", False),
        ("1234", "0", False),
    ],
)
def test_agent_with_the_user_id_of_root_or_the_board_is_refused(agent, board, accepted):
    """Bug: a second login name for root or the board account passed the name check.

    Bug: an existing board account with root's user ID passed, and the service ran as root.
    """
    task = next(t for t in tasks() if t["name"].startswith("Refuse an agent account"))
    env = jinja2.Environment(undefined=jinja2.StrictUndefined)
    entry = None if board is None else ["x", board, "999", "", "/nonexistent", "/bin/false"]
    values = {
        "decision_board_agent_uid": agent,
        "ansible_facts": {"getent_passwd": {"decision-board": entry}},
    }
    checks = task["ansible.builtin.assert"]["that"]
    assert all(env.compile_expression(check)(**values) for check in checks) is accepted


def test_archive_digest_is_checked_on_the_controller_before_root_extraction():
    """Changed runtime bytes would run as the board."""
    names = [next(key for key in task if key.startswith("ansible.builtin.")) for task in tasks()]
    assert names.index("ansible.builtin.unarchive") > names.index("ansible.builtin.stat")
    read = next(task for task in tasks() if "ansible.builtin.stat" in task)
    assert read["delegate_to"] == "localhost" and read["become"] is False
    assertions = [
        t["ansible.builtin.assert"]["that"] for t in tasks() if "ansible.builtin.assert" in t
    ]
    assert any(
        "decision_board_runtime_archive.stat.checksum == decision_board_archive_sha256" in a
        for a in assertions
    )


def test_service_runs_as_the_locked_account_with_no_network_and_two_writable_directories():
    """An agent process could rewrite an answer, or the backend could listen on the network."""
    service = unit("decision-board.service")
    assert service["User"] == service["Group"] == "decision-board"
    assert service["ExecStart"] == "/usr/local/bin/decision-board serve"
    assert service["RestrictAddressFamilies"] == "AF_UNIX" and service["PrivateNetwork"] == "true"
    assert service["StateDirectory"] == "decision-board" and service["StateDirectoryMode"] == "0700"
    assert service["RuntimeDirectory"] == "decision-board"
    assert service["RuntimeDirectoryMode"] == "0755"
    assert service["ProtectSystem"] == "strict" and service["ProtectHome"] == "true"
    assert service["NoNewPrivileges"] == "true" and service["CapabilityBoundingSet"] == ""
    assert "ReadWritePaths" not in service and "SupplementaryGroups" not in service


def test_notifier_keeps_the_agent_identity_that_reaches_orca_and_never_the_board_account():
    """A notifier under the board's account could read the store, and could not reach Orca."""
    service = unit("decision-board-notify.service")
    assert service["User"] == "agent" and "Group" not in service
    assert service["ExecStart"] == "/usr/local/bin/decision-board notify"
    assert service["Environment"] == "XDG_RUNTIME_DIR=/run/user/1234"
    assert service["NoNewPrivileges"] == "true" and "StateDirectory" not in service
    assert service["Type"] == "notify" and service["RuntimeDirectoryMode"] == "0700"
    assert service["WorkingDirectory"] == "/home/agent/slop-meister"


def test_a_refused_port_leaves_the_running_board_unchanged():
    """Bug: the board restarted with the new origin before the port conflict refused the deploy."""
    names = [task["name"] for task in tasks()]
    # A missing account or a non-tailnet name must also refuse before the first change.
    first_change = names.index("Create the locked board group")
    for check in (
        "Read the agent account that receives the notices",
        "Refuse a non-tailnet certificate origin",
        "Refuse an agent account with the rights of root or of the board",
    ):
        assert names.index(check) < first_change
    checks = names.index("Check the tailnet HTTPS routing")
    # A retry of a refused upgrade must not find the new entry in place behind a running board.
    assert checks < names.index("Install the fixed service and agent entry")
    assert checks < names.index("Install the protected board settings")
    start = names.index("Load and start the board, then its notifier")
    assert start < names.index("Serve the board privately through the existing Tailscale daemon")
    route = yaml.safe_load((ROLE / "tasks/https.yml").read_text())
    assert not [task for task in route if "--bg" in str(task.get("ansible.builtin.command"))]


def test_a_retry_restarts_the_board_on_the_installed_settings():
    """Bug: a retry after an interrupted deploy found the files in place and kept the old board."""
    start = next(t for t in tasks() if t["name"] == "Load and start the board, then its notifier")
    assert start["ansible.builtin.systemd_service"]["state"] == "restarted"


def test_settings_keep_the_store_private_and_the_origin_on_the_tailnet_name():
    """An origin other than the served name would let another page post an answer."""
    by_name = {task["name"]: task for task in tasks()}
    settings = by_name["Install the protected board settings"]["ansible.builtin.copy"]
    assert settings["dest"] == "/etc/slopmeister/decision-board.json"
    assert "'store': '/var/lib/decision-board/board.sqlite'" in settings["content"]
    env = jinja2.Environment(undefined=jinja2.StrictUndefined)
    env.filters["to_nice_json"] = json.dumps
    names = re.findall(r"\bdecision_board_\w+", settings["content"])
    values = dict.fromkeys(names, "x") | {"decision_board_tailnet_name": "agent.example.ts.net"}

    def origin(port):
        text = env.from_string(settings["content"]).render(values, decision_board_https_port=port)
        return json.loads(text)["origin"]

    # A browser omits the default port from its Origin header.
    assert origin(8445) == "https://agent.example.ts.net:8445"
    assert origin(443) == "https://agent.example.ts.net"
    name = by_name["Refuse a non-tailnet certificate origin"]["ansible.builtin.assert"]["that"]
    env.tests["match"] = lambda value, pattern: bool(re.match(pattern, value))
    check = env.compile_expression(name)
    assert check(decision_board_tailnet_name="agent.example.ts.net")
    assert not check(decision_board_tailnet_name="agent.example.invalid")
    status = by_name["Read the local tailnet state without logging other devices"]
    assert status["no_log"] is True


@pytest.mark.parametrize(
    "other",
    [
        pytest.param(
            {
                "hosts": {"agent-host": {}, "second": {}},
                "children": {"board": {"hosts": {"second": {}}}},
            },
            id="group-declared-twice",
        ),
        pytest.param({"hosts": {"board": {}}}, id="machine-named-board"),
    ],
)
def test_board_play_targets_only_the_machine_the_client_reads(tmp_path, other):
    """Bug: Ansible merged a second board group or chose a machine named board."""
    inventory = tmp_path / "hosts.json"
    inventory.write_text(
        json.dumps({"all": {"children": {"board": {"hosts": {"agent-host": {}}}, "site": other}}})
    )
    inventory.chmod(0o600)
    assert hosts.named(inventory, "board") == "agent-host"

    def targets(*chosen):
        listed = subprocess.run(
            [
                "ansible-playbook",
                "-i",
                str(inventory),
                *chosen,
                "--list-hosts",
                "playbooks/decision-board.yml",
            ],
            cwd=HOST / "ansible",
            capture_output=True,
            text=True,
            check=True,
            timeout=60,
        )
        return sorted(listed.stdout.split("hosts (", 1)[1].split()[1:])

    assert targets() != ["agent-host"]
    assert targets("-e", "decision_board_host=agent-host") == ["agent-host"]


def test_example_hosts_file_names_the_same_board_machine_to_ansible_and_to_the_client(tmp_path):
    """Two readers that disagreed would deploy the board on one machine and ask on another."""
    example = HOST.parent / "examples/hosts.json"
    listed = subprocess.run(
        ["ansible-inventory", "-i", str(example), "--list"],
        cwd=HOST / "ansible",
        capture_output=True,
        text=True,
        check=True,
        timeout=60,
    )
    assert json.loads(listed.stdout)["board"]["hosts"] == ["agent-host"]
    copy = tmp_path / hosts.HOSTS
    copy.parent.mkdir(parents=True)
    copy.write_bytes(example.read_bytes())
    copy.chmod(0o600)
    assert hosts.host(tmp_path, "board") == "agent-host"
