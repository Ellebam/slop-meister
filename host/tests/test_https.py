"""Evaluate route assertions with synthetic Serve state, without running a playbook."""

from pathlib import Path
import re

import jinja2
import pytest
import yaml

HOST = Path(__file__).resolve().parents[1]


def accepted(role, state):
    tasks = yaml.safe_load((HOST / f"ansible/roles/{role}/tasks/https.yml").read_text())
    env = jinja2.Environment(undefined=jinja2.StrictUndefined)
    env.tests["search"] = lambda value, pattern: bool(re.search(pattern, value))
    values = {
        f"{role}_serve": state,
        "grove_https_port": 8443,
        "grove_backend_port": 8769,
        "decision_board_https_port": 8445,
        "decision_board_web_socket": "/run/decision-board/web.sock",
        "ikarus_https_port": 8444,
        "ikarus_port": 8790,
    }
    results = []
    for task in tasks:
        if "ansible.builtin.assert" not in task:
            continue
        rows = state.get("Web", {}).items() if "loop" in task else [("", {})]
        for key, item in rows:
            context = values | {"item": {"key": key, "value": item}}
            condition = task.get("when", "true")
            if env.compile_expression(condition)(**context):
                checks = task["ansible.builtin.assert"]["that"]
                results.extend(env.compile_expression(check)(**context) for check in checks)
    return all(results)


@pytest.mark.parametrize(
    "role,port,proxy",
    [
        ("home_assistant", 443, "http://127.0.0.1:8123"),
        ("grove", 8443, "http://127.0.0.1:8769"),
        ("decision_board", 8445, "unix:/run/decision-board/web.sock"),
        ("ikarus", 8444, "http://127.0.0.1:8790"),
    ],
)
def test_existing_routes_survive_and_conflicts_refuse(role, port, proxy):
    handler = {"/": {"Proxy": proxy}}
    own = {
        "TCP": {str(port): {"HTTPS": True}},
        "Web": {f"agent.example.invalid:{port}": {"Handlers": handler}},
    }
    assert accepted(role, {})
    assert accepted(role, own)
    assert accepted(
        role, {"Web": {"other.example.invalid:9443": {"Handlers": {"/": {"Text": "other"}}}}}
    )
    assert not accepted(role, own | {"AllowFunnel": {"other.example.invalid:9443": True}})
    assert not accepted(role, {"TCP": {str(port): {"TCPForward": "localhost:9999"}}})
    conflict = {"Web": {f"agent.example.invalid:{port}": {"Handlers": {"/": {"Text": "other"}}}}}
    assert not accepted(role, conflict)


def test_board_refuses_a_foreground_funnel_and_a_second_path_on_its_port():
    """A second handler on the board's port would answer under the origin the board trusts."""
    board = {"/": {"Proxy": "unix:/run/decision-board/web.sock"}}
    name = "agent.example.invalid:8445"
    assert accepted("decision_board", {"Foreground": {"session": {"AllowFunnel": {name: False}}}})
    assert not accepted(
        "decision_board", {"Foreground": {"session": {"AllowFunnel": {"other:443": True}}}}
    )
    second = {"Web": {name: {"Handlers": board | {"/other": {"Text": "other"}}}}}
    assert not accepted("decision_board", second)
    # A foreground session keeps its listener apart, so the board's port must be free there too.
    foreground = {"Foreground": {"session": {"TCP": {"8445": {"HTTPS": True}}}}}
    assert not accepted("decision_board", foreground)
    assert accepted(
        "decision_board", {"Foreground": {"session": {"TCP": {"9443": {"HTTPS": True}}}}}
    )


def test_board_route_under_an_earlier_host_name_is_installed_again():
    """Bug: a handler kept under the machine's old name marked HTTPS ready for the new name."""
    tasks = yaml.safe_load((HOST / "ansible/roles/decision_board/tasks/https.yml").read_text())
    task = next(t for t in tasks if t["name"] == "Recognize the already-installed board route")
    env = jinja2.Environment(undefined=jinja2.StrictUndefined)
    env.tests["search"] = lambda value, pattern: bool(re.search(pattern, value))
    handler = {"Handlers": {"/": {"Proxy": "unix:/run/decision-board/web.sock"}}}
    values = {
        "decision_board_tailnet_name": "agent.example.ts.net",
        "decision_board_https_port": 8445,
        "decision_board_web_socket": "/run/decision-board/web.sock",
    }

    def ready(key):
        context = values | {"item": {"key": key, "value": handler}}
        return all(env.compile_expression(check)(**context) for check in task["when"])

    assert ready("agent.example.ts.net:8445")
    assert not ready("old-name.example.ts.net:8445")
