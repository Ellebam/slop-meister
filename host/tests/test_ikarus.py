"""Ikarus runs one reviewed release as a locked viewer and refuses settings it cannot quote."""

import configparser
import http.client
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import socket
import subprocess
import sys
import time
import urllib.parse

import jinja2
import pytest
import test_deploy
import yaml

HOST = Path(__file__).resolve().parents[1]
# The deploy tests' reviewed checkout, shared so this module can deploy Ikarus too.
deployment = test_deploy.deployment
ROLE = HOST / "ansible/roles/ikarus"
SETTINGS = {
    "ikarus_archive": "/reviewed/ikarus.tar",
    "ikarus_archive_sha256": "a" * 64,
    "ikarus_revision": "b" * 40,
    "ikarus_root": "/usr/local/lib/ikarus",
    "ikarus_state": "/var/lib/ikarus",
    "ikarus_host": "cedar",
    "ikarus_publisher": "operator",
    "ikarus_home": "/home/operator",
    "ikarus_slopmeister_path": "slop-meister/bin/slopmeister",
    "ikarus_board_origin": "https://board.example.ts.net:8445",
    "ikarus_dispatcher": "Bobbin",
    "ikarus_labels": {"mac": "Mac"},
    "ikarus_colours": {"bobbin": 2},
    "ikarus_oversees": {"bobbin": ["alpha", "beta"]},
    "ikarus_tailnet_name": "cedar.example.ts.net",
}


def values(**overrides):
    """The role defaults under the settings, with derived paths resolved as Ansible does."""
    loaded = yaml.safe_load((ROLE / "defaults/main.yml").read_text()) | SETTINGS | overrides
    for name in ("ikarus_slopmeister", "ikarus_node"):
        loaded[name] = jinja2.Template(loaded[name]).render(**loaded)
    return loaded


def tasks():
    return yaml.safe_load((ROLE / "tasks/main.yml").read_text())


def rendered(template, **overrides):
    env = jinja2.Environment(loader=jinja2.FileSystemLoader(ROLE / "templates"))
    env.filters["dirname"] = lambda value: str(Path(value).parent)
    env.filters["to_json"] = lambda value, **options: json.dumps(value, **options)
    facts = {"getent_passwd": {"operator": ["x", "1000"]}}
    context = values(**{"ansible_facts": facts, "ikarus_senders": [{"name": "mac"}]} | overrides)
    return env.get_template(template).render(**context)


def service(template, **overrides):
    config = configparser.ConfigParser(interpolation=None, strict=False)
    config.optionxform = str
    config.read_string(rendered(template, **overrides))
    return config["Service"]


def environment(text):
    """Every Environment= word of a unit, unquoted the way systemd reads them."""
    lines = [
        line.removeprefix("Environment=")
        for line in text.splitlines()
        if line.startswith("Environment=")
    ]
    return dict(word.split("=", 1) for line in lines for word in shlex.split(line))


def play(tmp_path, wanted, **settings):
    """The named role tasks, run by the real Ansible on this machine without privileges."""
    chosen = [task for task in tasks() if task["name"].startswith(wanted)]
    playbook = tmp_path / "play.yml"
    playbook.write_text(
        yaml.safe_dump([{"hosts": "localhost", "gather_facts": False, "tasks": chosen}])
    )
    extra = values(**{"role_path": str(ROLE), "ikarus_senders": []} | settings)
    env = os.environ | {
        "ANSIBLE_HOME": str(tmp_path / "ansible-home"),
        "ANSIBLE_LOCAL_TEMP": str(tmp_path / "tmp"),
    }
    runner = Path(sys.executable).with_name("ansible-playbook")
    command = [
        str(runner),
        "-i",
        "localhost,",
        "-c",
        "local",
        str(playbook),
        "-e",
        json.dumps(extra),
    ]
    return subprocess.run(command, env=env, capture_output=True, text=True, check=False, timeout=90)


@pytest.mark.parametrize(
    "setting, value, check",
    [
        ("ikarus_root", "/usr/local/lib/../ikarus", "select('in'"),
        ("ikarus_state", "/var/lib/ikarus state", "ikarus_state is match"),
        ("ikarus_home", "home/operator", "ikarus_home is match"),
        ("ikarus_slopmeister_path", "../bin/slopmeister", "'..' not in ikarus_slopmeister_path"),
        ("ikarus_board_origin", "http://board.example.ts.net", "ikarus_board_origin == ''"),
        ("ikarus_labels", {"mac": "Mac' 'IKARUS_ORIGIN=http://x"}, "is not search"),
        ("ikarus_dispatcher", "Lead%n", "is not search"),
        ("ikarus_publisher", "root", "ikarus_publisher is match"),
        ("ikarus_revision", "b" * 39, "ikarus_revision is match"),
    ],
)
def test_role_refuses_a_value_that_could_leave_its_path_or_systemd_word(
    tmp_path, setting, value, check
):
    """Each path reaches a unit line and the forced command, each setting is one quoted word."""
    result = play(tmp_path, "Require a reviewed", **{setting: value})
    assert result.returncode != 0 and check in result.stdout, result.stdout + result.stderr


def test_role_accepts_the_example_settings_and_an_empty_board_origin(tmp_path):
    example = yaml.safe_load((HOST / "ansible/vars.example.yml").read_text())
    settings = {name: value for name, value in example.items() if name.startswith("ikarus_")}
    for board in (SETTINGS["ikarus_board_origin"], ""):
        result = play(tmp_path, "Require a reviewed", **settings | {"ikarus_board_origin": board})
        assert result.returncode == 0 and "All assertions passed" in result.stdout, result.stdout


def test_archive_digest_is_checked_on_the_controller_before_root_extraction():
    """Changed runtime bytes would run as root while the manifest is counted."""
    names = [next(key for key in task if key.startswith("ansible.builtin.")) for task in tasks()]
    read = next(
        task
        for task in tasks()
        if task["name"] == "Verify the release archive before root extraction"
    )
    assert read["delegate_to"] == "localhost" and read["become"] is False
    checked = next(task for task in tasks() if task["name"] == "Refuse changed release bytes")
    assert (
        "ikarus_release_archive.stat.checksum == ikarus_archive_sha256"
        in checked["ansible.builtin.assert"]["that"]
    )
    assert names.index("ansible.builtin.unarchive") > tasks().index(checked)
    counted = next(task for task in tasks() if task["name"].startswith("Count the checksums"))
    assert counted["ansible.builtin.command"]["argv"][1:3] == [
        "--permission",
        "--allow-fs-read={{ ikarus_root }}/releases/{{ ikarus_revision }}",
    ]


@pytest.mark.parametrize(
    "selector, accepted",
    [
        (None, True),
        ("/usr/local/lib/ikarus/releases/" + "c" * 40, True),
        ("/usr/local/lib/ikarus/releases/" + "c" * 40 + "/../../../etc", False),
        ("/tmp/releases/" + "c" * 40, False),
        ("directory", False),
    ],
)
def test_release_selector_is_switched_only_from_a_release_of_this_root(selector, accepted):
    """The switch replaces what current names, so an unrelated link or folder stops the play."""
    task = next(task for task in tasks() if task["name"] == "Refuse an unrelated release selector")
    env = jinja2.Environment()
    env.tests["match"] = lambda value, pattern: re.match(pattern, value) is not None
    env.filters["regex_escape"] = re.escape
    stat = {"exists": selector is not None, "islnk": selector not in (None, "directory")}
    current = {"stat": stat | ({"lnk_source": selector} if stat["islnk"] else {})}
    context = values(ikarus_current=current)
    checks = task["ansible.builtin.assert"]["that"]
    assert all(env.compile_expression(check)(**context) for check in checks) is accepted


def test_viewer_uses_its_own_identity_read_only_state_and_bounded_resources():
    viewer = service("ikarus.service.j2")
    assert viewer["User"] == viewer["Group"] == "ikarus"
    assert viewer["ProtectHome"] == "tmpfs" and viewer["ProtectSystem"] == "strict"
    assert viewer["ReadOnlyPaths"] == SETTINGS["ikarus_state"]
    assert (
        "--permission" in viewer["ExecStart"] and "--allow-child-process" not in viewer["ExecStart"]
    )
    assert viewer["NoNewPrivileges"] == "true" and viewer["CapabilityBoundingSet"] == ""
    assert viewer["MemoryMax"] == "192M" and viewer["TasksMax"] == "32"


def test_collector_runs_as_the_publisher_and_names_the_host_dispatcher_and_labels():
    text = rendered("ikarus-collector.service.j2")
    env = environment(text)
    assert (env["IKARUS_HOST"], env["IKARUS_DISPATCHER"]) == ("cedar", "Bobbin")
    assert json.loads(env["IKARUS_LABELS"]) == {"mac": "Mac"}
    assert env["IKARUS_SLOPMEISTER"] == "/home/operator/slop-meister/bin/slopmeister"
    collector = service("ikarus-collector.service.j2")
    assert (
        collector["User"] == "operator" and collector["ReadWritePaths"] == SETTINGS["ikarus_state"]
    )
    assert collector["Restart"] == "always" and "collect.mjs --continuous" in collector["ExecStart"]


def test_node_pin_of_ci_and_the_role_is_one_version():
    """CI tests the runtime on the Node the role installs."""
    pinned = (HOST / ".node-version").read_text().strip()
    assert pinned == str(values()["ikarus_node_version"])


def released_viewer(tmp_path, **overrides):
    """The rendered viewer over a release laid out as the role installs it, on a free port."""
    root, state = tmp_path.resolve() / "root", tmp_path.resolve() / "state"
    release = root / "releases" / ("b" * 40)
    shutil.copytree(HOST / "ikarus", release, ignore=shutil.ignore_patterns("*.png", "docs"))
    (root / "current").symlink_to(release)
    state.mkdir()
    settings = {"ikarus_root": str(root), "ikarus_state": str(state), **overrides}
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    arguments = service("ikarus.service.j2", **settings)["ExecStart"].split()[1:]
    env = environment(rendered("ikarus.service.j2", **settings)) | {"IKARUS_PORT": str(port)}
    return arguments, env


def request(env, path):
    """One loopback GET with the origin's host, or None while nothing listens yet."""
    connection = http.client.HTTPConnection("127.0.0.1", int(env["IKARUS_PORT"]), timeout=2)
    try:
        host = urllib.parse.urlsplit(env["IKARUS_ORIGIN"]).netloc
        connection.request("GET", path, headers={"Host": host})
        response = connection.getresponse()
        return response.status, json.loads(response.read())
    except ConnectionRefusedError:
        return None


def answer(arguments, env, path):
    """The first answer of a viewer started with the unit's flags and settings."""
    node = shutil.which("node")
    with subprocess.Popen(
        [node, *arguments], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
    ) as viewer:
        try:
            deadline = time.monotonic() + 10
            while (result := request(env, path)) is None:
                assert viewer.poll() is None, (
                    f"viewer exited {viewer.returncode}: {viewer.stdout.read()}"
                )
                assert time.monotonic() < deadline, "viewer never answered on loopback"
                time.sleep(0.1)
            return result
        finally:
            viewer.terminate()


def test_viewer_serves_loopback_under_the_unit_flags(tmp_path):
    """Node 26 gates the network behind --allow-net, so without it the viewer never listens."""
    status, body = answer(*released_viewer(tmp_path), "/api/state")
    assert status == 200 and "sessions" in body, body


def test_viewer_gives_the_page_the_board_address_and_the_bot_tables(tmp_path):
    """Without the board address the page has no Decisions, without the tables no colours."""
    arguments, env = released_viewer(tmp_path)
    assert env["IKARUS_ORIGIN"] == "https://cedar.example.ts.net:8444"
    status, body = answer(arguments, env, "/api/config")
    assert status == 200 and body == {
        "board": SETTINGS["ikarus_board_origin"],
        "colours": SETTINGS["ikarus_colours"],
        "oversees": SETTINGS["ikarus_oversees"],
    }, body


@pytest.mark.parametrize(
    "senders, hosts",
    [
        ([], [("cedar", "viewer")]),
        (
            [{"name": "mac"}, {"name": "mac-mini"}],
            [("cedar", "viewer"), ("mac", "sender"), ("mac-mini", "sender")],
        ),
    ],
)
def test_viewer_lists_every_sender_and_a_silent_one_reads_unavailable(tmp_path, senders, hosts):
    """One machine alone needs no sender, and a configured sender that never sent still shows."""
    arguments, env = released_viewer(tmp_path, ikarus_senders=senders)
    status, body = answer(arguments, env, "/api/state")
    listed = sorted((host["id"], host["role"], host["status"]) for host in body["hosts"])
    assert status == 200 and listed == [(name, role, "unavailable") for name, role in hosts], body


def test_deploy_targets_the_machine_of_the_ikarus_group(deployment):
    """The viewer and the board may live on different machines, so each play takes its own."""
    path = deployment[0].parent / "hosts.json"
    groups = {"board": {"hosts": {"board-host": {}}}, "ikarus": {"hosts": {"viewer-host": {}}}}
    path.write_text(json.dumps({"all": {"children": groups}}))
    result = test_deploy.deploy(deployment, "ikarus")
    assert result.returncode == 0, result.stdout + result.stderr
    [call] = [json.loads(line) for line in deployment[2].read_text().splitlines()]
    assert json.loads(call[-2])["ikarus_target"] == "viewer-host"
    del groups["ikarus"]
    path.write_text(json.dumps({"all": {"children": groups}}))
    refused = test_deploy.deploy(deployment, "ikarus")
    assert refused.returncode != 0 and "names no machine for ikarus" in refused.stderr
