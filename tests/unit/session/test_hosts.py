"""The hosts file names the one machine of each optional part, and each machine its own alias."""

import json
import os
import signal

import pytest

from slopmeister.session import hosts


def write(home, inventory, mode=0o600):
    path = home / hosts.HOSTS
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(inventory if isinstance(inventory, str) else json.dumps(inventory))
    path.chmod(mode)
    return path


def inventory(**groups):
    return {"all": {"children": {name: {"hosts": members} for name, members in groups.items()}}}


@pytest.mark.parametrize("children", [{}, {"children": None}, {"children": {}}])
@pytest.mark.parametrize("place", ["in-all", "beside-all", "without-all"])
def test_part_runs_on_the_one_machine_of_its_group(tmp_path, children, place):
    """Bug: an empty child mapping or a group beside `all`, which Ansible reads, was refused."""
    group = {
        "board": {"hosts": {"agent-host": {"ansible_host": "agent.example.invalid"}}} | children
    }
    shapes = {"in-all": {"all": {"children": group}}, "beside-all": {"all": {}} | group}
    write(tmp_path, shapes.get(place, group))
    assert hosts.host(tmp_path, "board") == "agent-host"


@pytest.mark.parametrize("groups", [{}, {"board": {}}, {"other": {"agent-host": {}}}])
def test_part_without_a_machine_is_not_set_up(tmp_path, groups):
    write(tmp_path, inventory(**groups))
    assert hosts.host(tmp_path, "board") is None


@pytest.mark.parametrize(
    "top",
    [
        {},
        {"hosts": {"workstation": {}}},
        {"children": {"board": None, "other": {"hosts": {"workstation": {}}}}},
        {"children": {"board": {"hosts": None}}},
        {"hosts": {"workstation": {}}, "children": None},
        None,
    ],
    ids=["empty", "hosts-only", "null-group", "null-hosts", "null-children", "null-all"],
)
def test_valid_inventory_without_child_groups_has_no_part(tmp_path, top):
    """Bug: Ansible read this file, but the client called it damaged and left the no-board route."""
    write(tmp_path, {"all": top})
    assert hosts.host(tmp_path, "board") is None


def test_machine_without_a_hosts_file_has_no_optional_part(tmp_path):
    assert hosts.host(tmp_path, "board") is None


@pytest.mark.parametrize(
    "damage",
    [
        "[]",
        "{",
        '{"all": []}',
        '{"all": {"hosts": ["workstation"]}}',
        '{"all": {"children": {"board": {"hosts": ["agent-host"]}}}}',
        '{"all": {"children": {"board": {"hosts": {"agent-host": "x"}}}}}',
        json.dumps(inventory(board={"agent-host": {}, "second": {}})),
        json.dumps(inventory(board={"Agent Host": {}})),
        '{"all": {"children": {"board": {"children": {"inner": {"hosts": {"agent-host": {}}}}}}}}',
        '{"all": {"children": {"board": {"hosts": {"agent-host": {}}, "children": []}}}}',
        '{"all": {"children": {"board": {"hosts": {"agent-host": {}}}}}, "board": {}}',
        '{"all": {"children": ["other"]}}',
        " " * (hosts.MAX_BYTES + 1),
    ],
    ids=[
        "list",
        "broken",
        "no-groups",
        "top-host-list",
        "host-list",
        "host-scalar",
        "two",
        "bad-alias",
        "nested",
        "child-list",
        "declared-twice",
        "children-list",
        "oversized",
    ],
)
def test_damaged_hosts_file_is_an_error_and_never_a_missing_part(tmp_path, damage):
    """A client that read damage as "not set up" would send its question to chat in silence."""
    write(tmp_path, damage)
    with pytest.raises(ValueError, match="hosts file"):
        hosts.host(tmp_path, "board")


def test_hosts_file_link_without_a_target_is_an_error_and_never_a_missing_part(tmp_path):
    """Bug: a broken link read as "no board", so questions went to chat in silence."""
    path = tmp_path / hosts.HOSTS
    path.parent.mkdir(parents=True)
    path.symlink_to(tmp_path / "moved-away.json")
    with pytest.raises(ValueError, match="hosts file"):
        hosts.host(tmp_path, "board")


@pytest.fixture
def no_hang():
    """A blocked open would stop the client for good, so the test fails after five seconds."""

    def expire(*_):
        # Not an OSError, which the alias reader would read as a missing file.
        pytest.fail("the reader blocked")

    previous = signal.signal(signal.SIGALRM, expire)
    signal.alarm(5)
    yield
    signal.alarm(0)
    signal.signal(signal.SIGALRM, previous)


def test_named_pipe_as_hosts_file_is_refused_without_blocking(tmp_path, no_hang):
    """Bug: open waited for a writer that never came."""
    path = tmp_path / hosts.HOSTS
    path.parent.mkdir(parents=True)
    os.mkfifo(path, 0o600)
    with pytest.raises(ValueError, match="not a regular file"):
        hosts.host(tmp_path, "board")


def test_named_pipe_as_own_alias_is_refused_without_blocking(tmp_path, no_hang):
    alias = tmp_path / hosts.HOST_ALIAS
    alias.parent.mkdir(parents=True)
    os.mkfifo(alias, 0o600)
    with pytest.raises(ValueError, match="machine alias"):
        hosts.own(tmp_path)


def test_hosts_file_link_to_a_regular_file_is_read(tmp_path):
    target = write(tmp_path / "kept", inventory(board={"agent-host": {}}))
    path = tmp_path / hosts.HOSTS
    path.parent.mkdir(parents=True)
    path.symlink_to(target)
    assert hosts.host(tmp_path, "board") == "agent-host"


def test_kept_copy_holds_the_checked_bytes(tmp_path):
    """The deploy hands Ansible this copy, so a later change to the file cannot reach root."""
    path = write(tmp_path, inventory(board={"agent-host": {}}))
    kept = tmp_path / "kept.json"
    assert hosts.named(path, "board", kept) == "agent-host"
    assert kept.read_bytes() == path.read_bytes()


def test_hosts_file_another_account_can_write_is_refused(tmp_path):
    """The file chooses the machine that receives each question."""
    write(tmp_path, inventory(board={"agent-host": {}}), mode=0o666)
    with pytest.raises(ValueError, match="unsafe hosts file"):
        hosts.host(tmp_path, "board")


def test_own_alias_is_read_with_or_without_its_newline(tmp_path):
    alias = tmp_path / hosts.HOST_ALIAS
    alias.parent.mkdir(parents=True)
    for text in ("workstation\n", "workstation"):
        alias.write_text(text)
        alias.chmod(0o600)
        assert hosts.own(tmp_path) == "workstation"


@pytest.mark.parametrize("mode", [0o620, 0o602])
def test_own_alias_another_account_can_write_is_refused(tmp_path, mode):
    """Bug: the alias decides whether a question goes over SSH, but anyone could rewrite it."""
    alias = tmp_path / hosts.HOST_ALIAS
    alias.parent.mkdir(parents=True)
    alias.write_text("workstation\n")
    alias.chmod(mode)
    with pytest.raises(ValueError, match="unsafe machine alias"):
        hosts.own(tmp_path)


@pytest.mark.parametrize(
    "text", [None, "", "../elsewhere\n", "Work Station\n", "a" * 33, "a" * 1048576]
)
def test_missing_or_invalid_own_alias_is_refused(tmp_path, text):
    if text is not None:
        alias = tmp_path / hosts.HOST_ALIAS
        alias.parent.mkdir(parents=True)
        alias.write_text(text)
        alias.chmod(0o600)
    with pytest.raises(ValueError, match="missing or invalid machine alias"):
        hosts.own(tmp_path)
