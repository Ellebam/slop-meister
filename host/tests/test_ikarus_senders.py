"""Ikarus admits each sender only by its own key, name and address, on the viewer and on the Mac."""

import os
import plistlib
import shutil
import subprocess
import sys

from test_ikarus import HOST, play, tasks, values
import yaml

ROOT = HOST.parent
WANTED = (
    "Require a reviewed",
    "Require each",
    "Inspect the existing",
    "Require an existing",
    "Read existing",
    "Refuse a receiver",
    "Refuse unsafe",
    "Preserve every existing key",
)


def synthetic_key(mark):
    """An ed25519-shaped public key that no machine holds."""
    return "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI" + mark * 43


def authorize(tmp_path, senders, existing=""):
    """The role's sender checks and forced-command task, run on a local authorization file."""
    home = tmp_path / "home"
    (home / ".ssh").mkdir(parents=True, exist_ok=True)
    keys = home / ".ssh/authorized_keys"
    if existing is None:
        keys.unlink(missing_ok=True)
    else:
        keys.write_text(existing)
    result = play(tmp_path, WANTED, ikarus_home=str(home), ikarus_senders=senders)
    return result, keys.read_text() if keys.exists() else None


def receiver(key, name="", address="100.64.0.2"):
    """A forced-command line in the form the role writes, with or without a sender name."""
    command = f"{values()['ikarus_node']} /usr/local/lib/ikarus/current/receive.mjs /var/lib/ikarus"
    return f'from="{address}",restrict,command="{command}{" " + name if name else ""}" {key}'


def test_each_sender_gets_its_own_forced_name_and_address_and_an_unnamed_line_gains_its_name(
    tmp_path,
):
    """A second Mac's key must never write the first Mac's snapshot."""
    first, second = synthetic_key("A"), synthetic_key("B")
    earlier, named = receiver(first), receiver(first, "mac")
    mac = {"name": "mac", "key": first, "address": "100.64.0.2"}
    result, lines = authorize(tmp_path, [mac], f"ssh-ed25519 KEEP admin\n{earlier}\n")
    assert result.returncode == 0, result.stdout + result.stderr
    assert lines == f"ssh-ed25519 KEEP admin\n{named}\n"
    two = [mac, {"name": "mac-mini", "key": second, "address": "100.64.0.3"}]
    result, lines = authorize(tmp_path, two, lines)
    assert result.returncode == 0, result.stdout + result.stderr
    third = receiver(second, "mac-mini", "100.64.0.3")
    assert lines.splitlines() == ["ssh-ed25519 KEEP admin", named, third]
    again, same = authorize(tmp_path, two, lines)
    assert again.returncode == 0 and same == lines and "changed=0" in again.stdout, again.stdout


def test_a_viewer_without_senders_refuses_a_receiver_line_left_from_an_earlier_sender(tmp_path):
    """A sender removed from the list must not keep writing snapshots."""
    left = f"ssh-ed25519 KEEP admin\n{receiver(synthetic_key('A'), 'mac')}\n"
    result, lines = authorize(tmp_path, [], left)
    assert result.returncode != 0 and "Remove the Ikarus receiver lines" in result.stdout, (
        result.stdout
    )
    assert lines == left
    result, lines = authorize(tmp_path, [], "ssh-ed25519 KEEP admin\n")
    assert result.returncode == 0 and lines == "ssh-ed25519 KEEP admin\n", result.stdout
    # One machine alone needs no authorization file.
    result, lines = authorize(tmp_path, [], None)
    assert result.returncode == 0 and lines is None, result.stdout + result.stderr


def test_role_refuses_a_receiver_line_left_from_a_sender_removed_while_another_stays(tmp_path):
    """Removing one of two Macs must not leave its key able to write snapshots."""
    first, second = synthetic_key("A"), synthetic_key("B")
    mac = {"name": "mac", "key": first, "address": "100.64.0.2"}
    left = f"{receiver(first, 'mac')}\n{receiver(second, 'mac-mini', '100.64.0.3')}\n"
    result, lines = authorize(tmp_path, [mac], left)
    assert result.returncode != 0 and "Resolve unsafe or conflicting" in result.stdout, (
        result.stdout
    )
    assert lines == left


def test_role_refuses_senders_that_share_a_name_key_or_address_or_break_the_name_rule(tmp_path):
    first, second = synthetic_key("A"), synthetic_key("B")
    mac = {"name": "mac", "key": first, "address": "100.64.0.2"}
    mini = {"name": "mac-mini", "key": second, "address": "100.64.0.3"}
    cases = {
        "ikarus_senders | map(attribute='name') | unique": [
            mac,
            mini,
            mini | {"key": synthetic_key("C"), "address": "100.64.0.4"},
        ],
        "ikarus_senders | map(attribute='key') | unique": [
            mac,
            mac | {"name": "mac-mini", "address": "100.64.0.3"},
        ],
        "ikarus_senders | map(attribute='address') | unique": [
            mac,
            mac | {"name": "mac-mini", "key": second},
        ],
        "ikarus_host not in": [mac, mini | {"name": "cedar"}],
        "item.name is match": [mac, mini | {"name": "../cedar"}],
        "item.name != 'cursor'": [mac, mini | {"name": "cursor"}],
        "item.keys()": [mac, mini | {"command": "sh"}],
        "item.address is match": [mac, mini | {"address": "100.64.0.3\n"}],
    }
    for expected, senders in cases.items():
        result, lines = authorize(tmp_path, senders)
        assert result.returncode != 0 and expected in result.stdout, expected + result.stdout
        assert lines == ""


def test_role_refuses_a_hidden_copy_or_a_mac_name_still_bound_to_another_key(tmp_path):
    """A tab hides an unrestricted copy, or a replaced key keeps writing its Mac's snapshot."""
    first, second, old = synthetic_key("A"), synthetic_key("B"), synthetic_key("C")
    two = [
        {"name": "mac", "key": first, "address": "100.64.0.2"},
        {"name": "mac-mini", "key": second, "address": "100.64.0.3"},
    ]
    stale = receiver(old, "mac-mini", "100.64.0.9") + "\n"
    command = stale.split('command="')[1].split('"')[0]
    cases = (
        second.replace(" ", "\t") + " copy\n",
        stale,
        receiver(old, address="100.64.0.9") + "\n",
        f'command="{command}",restrict,from="100.64.0.9" {old}\n',
        " \t" + stale,
        # sshd runs the command in a shell, which removes these quotes and blanks before the
        # receiver reads the name.
        stale.replace(' mac-mini"', " 'mac-mini'\""),
        stale.replace(' mac-mini"', '  mac-mini"'),
    )
    for existing in cases:
        result, lines = authorize(tmp_path, two, existing)
        assert result.returncode != 0, existing + result.stdout
        assert "Resolve unsafe or conflicting sender authorizations" in result.stdout, result.stdout
        assert lines == existing


def test_forced_command_is_written_only_into_an_existing_file_with_the_listed_key():
    task = next(
        task["ansible.builtin.lineinfile"]
        for task in tasks()
        if "ansible.builtin.lineinfile" in task
    )
    assert (
        "restrict,command=" in task["line"]
        and "from=" in task["line"]
        and "/receive.mjs " in task["line"]
    )
    assert task["create"] is False and task["regexp"].endswith("{{ item.key | regex_escape }}$")


def installer():
    command = yaml.safe_load((ROOT / "taskfiles/host.yml").read_text())["tasks"][
        "ikarus:mac:install"
    ]["cmds"][0]
    return command.split("<<'INSTALL'\n", 1)[1].split("\nINSTALL\n", 1)[0]


def mac_home(tmp_path):
    home = tmp_path / "home"
    (home / ".ssh").mkdir(parents=True, mode=0o700)
    key = home / ".ssh/ikarus-sender"
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(key)], check=True)
    return home, " ".join(key.with_suffix(".pub").read_text().split()[:2])


def install(tmp_path, home, senders):
    settings = tmp_path / "settings.yml"
    (tmp_path / "known_hosts").write_text("viewer.example.invalid ssh-ed25519 AAAA\n")
    settings.write_text(
        yaml.safe_dump(
            {
                "ikarus_senders": senders,
                "ikarus_send_target": "operator@viewer.example.invalid",
                "ikarus_known_hosts": "known_hosts",
                "ikarus_slopmeister_path": "slop-meister/bin/slopmeister",
                "ikarus_dispatcher": "Bobbin",
                "ikarus_labels": {"mac": "Mac"},
            }
        )
    )
    environment = os.environ | {"HOME": str(home)}
    return subprocess.run(
        [sys.executable, "-", str(settings)],
        input=installer(),
        cwd=ROOT,
        env=environment,
        capture_output=True,
        text=True,
        check=False,
        timeout=20,
    )


def test_installer_takes_the_mac_name_from_the_sender_list_by_its_key(tmp_path):
    """A second Mac must not send as the first, and a Mac outside the list must not install."""
    home, public = mac_home(tmp_path)
    refused = install(
        tmp_path, home, [{"name": "mac", "key": synthetic_key("A"), "address": "100.64.0.2"}]
    )
    assert refused.returncode != 0 and "List this Mac in ikarus_senders" in refused.stderr, (
        refused.stderr
    )
    assert not (home / "Library").exists()
    result = install(tmp_path, home, [{"name": "mac-mini", "key": public, "address": "100.64.0.3"}])
    assert result.returncode == 0, result.stderr
    root = home / "Library/Application Support/Ikarus"
    job = plistlib.loads((home / "Library/LaunchAgents/local.ikarus.plist").read_bytes())
    assert job["ProgramArguments"] == ["/bin/bash", str(root / "sender.sh")]
    assert job["EnvironmentVariables"] | {"PATH": ""} == {
        "PATH": "",
        "IKARUS_HOST": "mac-mini",
        "IKARUS_SLOPMEISTER": str(home / "slop-meister/bin/slopmeister"),
        "IKARUS_SEND_TARGET": "operator@viewer.example.invalid",
        "IKARUS_SEND_HOST_KEY_ALIAS": "",
        "IKARUS_DISPATCHER": "Bobbin",
        "IKARUS_LABELS": '{"mac":"Mac"}',
    }
    assert (root / "sender.pub").read_text() == public + "\n"
    assert (root / "known_hosts").read_text() == (tmp_path / "known_hosts").read_text()
    assert (root / "collect.mjs").is_file() and not list(root.glob("*.test.mjs"))


def test_sender_cannot_fall_back_to_the_dispatcher_key_or_agent():
    sender = (HOST / "ikarus/send.mjs").read_text()
    for option in (
        "'-F', '/dev/null'",
        "IdentitiesOnly=yes",
        "IdentityAgent=none",
        "StrictHostKeyChecking=yes",
        "ClearAllForwardings=yes",
        "ForwardAgent=no",
        "ControlMaster=no",
        "ControlPath=none",
    ):
        assert option in sender


def test_sender_known_hosts_path_with_spaces_is_one_openssh_filename(tmp_path):
    """The Mac keeps the file under Application Support, so its path has a space."""
    root = tmp_path / ("Application Support " + "p " * 40).rstrip()
    root.mkdir()
    (root / "known_hosts").write_text("# synthetic parser fixture\n")
    program = """
      import {execFileSync} from 'node:child_process';
      import {sshArguments} from './host/ikarus/send.mjs';
      const args = sshArguments(process.argv[1]);
      console.log(execFileSync('ssh', ['-G', ...args], {encoding: 'utf8'}));
    """
    environment = os.environ | {
        "LC_ALL": "C",
        "IKARUS_SEND_TARGET": "viewer@viewer.example.test",
        "IKARUS_SEND_HOST_KEY_ALIAS": "192.0.2.1",
    }
    result = subprocess.run(
        [shutil.which("node"), "--input-type=module", "-e", program, str(root)],
        cwd=ROOT,
        env=environment,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=10,
        check=False,
    )
    assert result.returncode == 0, result.stderr
    lines = result.stdout.splitlines()
    assert f"userknownhostsfile {root / 'known_hosts'}" in lines
    assert {"user viewer", "hostname viewer.example.test", "hostkeyalias 192.0.2.1"} <= set(
        lines
    ), result.stdout
