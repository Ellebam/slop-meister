"""Remote dispatch must not prepare a workspace on the calling machine."""

import io
import os
from pathlib import Path
import shlex
import subprocess
from types import SimpleNamespace

import pytest

from slopmeister.launch import cli
from slopmeister.session import remote_ssh
from slopmeister.slots import up


@pytest.fixture(autouse=True)
def dedicated_config(tmp_path, monkeypatch):
    monkeypatch.setenv("HOME", str(tmp_path))
    config = tmp_path / ".ssh/slopmeister-remote.conf"
    config.parent.mkdir(mode=0o700)
    config.write_text("Host remote-box\nHost box\n")
    config.chmod(0o600)


@pytest.mark.parametrize(
    "entry,args",
    [
        (cli.main, ["~/repo", "example-client", "example-client-one"]),
        (up.main, ["~/repo", "example-client", "example-client-one"]),
    ],
)
@pytest.mark.parametrize("host_args", [["--host", "remote-box"], ["--host=remote-box"]])
def test_remote_dispatch_precedes_local_repository_and_slot_resolution(
    monkeypatch, entry, args, host_args
):
    """Bug: --host reaches local path resolution or allocates local resources."""
    calls = []

    def run(argv, **kwargs):
        calls.append((argv, kwargs))
        return subprocess.CompletedProcess(argv, 0, "remote-ready\n", "")

    def local(*args):
        pytest.fail("remote request reached local preparation")

    monkeypatch.setattr(subprocess, "run", run)
    monkeypatch.setattr(cli, "_validate", local)
    monkeypatch.setattr(up, "_context", local)
    monkeypatch.setattr("sys.stdin", io.StringIO("Mode: freeform\nUnicode: ä\n"))
    assert entry([*args, *host_args, "--tool", "codex"]) == 0
    assert len(calls) == 2
    assert all(call[0][0] == "ssh" for call in calls)
    assert "remote-box" in calls[1][0]
    assert "'~/repo'" in shlex.split(calls[1][0][-1])[-1]


def test_post_open_diagnostic_failure_keeps_may_be_live(monkeypatch):
    """Bug: a closed SSH stderr makes the slot caller roll back a live worker."""
    from slopmeister.launch.model import Launch

    launch = Launch("example-client", "example-client-one", "/repo")
    launch.open_attempted = True

    def fail(*args):
        raise BrokenPipeError("closed output")

    monkeypatch.setattr(cli, "_validate", lambda *args: launch)
    monkeypatch.setattr(cli, "_launch", fail)
    monkeypatch.setattr(cli.traceback, "print_exception", fail)
    assert cli.run([]) == (1, True)


@pytest.mark.parametrize(
    "args",
    [
        ["--host"],
        ["--host", "-F"],
        ["--host", "x;touch BAD"],
        ["--host", "box", "--host", "other"],
        ["--host", "box\nother"],
    ],
)
def test_invalid_host_never_reaches_ssh(monkeypatch, args):
    """Bug: an alias becomes an SSH option or shell expression."""
    from slopmeister.errors import UsageError
    from slopmeister.launch import remote

    def forbidden(*args, **kwargs):
        pytest.fail("invalid host reached SSH")

    monkeypatch.setattr(subprocess, "run", forbidden)
    with pytest.raises(UsageError, match="dedicated SSH alias"):
        remote.launch(["example-client", "example-client-one", *args], ["plot-session"])


def test_native_tool_host_flag_is_not_a_remote_destination():
    """Bug: a native tool's --host after the separator retargets the launcher."""
    from slopmeister.launch import remote

    args = ["example-client", "example-client-one", "--", "--host", "tool-value"]
    assert remote.selected(args) == ("", args)


@pytest.mark.parametrize("failure", [OSError("missing ssh"), subprocess.TimeoutExpired("ssh", 45)])
def test_preflight_errors_never_start_launch(monkeypatch, failure):
    """Bug: an unavailable SSH binary or timeout falls through to launching."""
    from slopmeister.errors import SlopmeisterError
    from slopmeister.launch import remote

    def fail(*args, **kwargs):
        raise failure

    monkeypatch.setattr(subprocess, "run", fail)
    with pytest.raises(SlopmeisterError, match="nothing launched"):
        remote.launch(["example-client", "example-client-one", "--host", "box"], ["plot-session"])


def test_post_open_stop_with_closed_stderr_keeps_resources(monkeypatch):
    """Bug: a failed delivery diagnostic enters the slot rollback after opening a worker."""
    from slopmeister.launch.model import Launch, Stop

    launch = Launch("example-client", "example-client-one", "/repo")
    launch.open_attempted = True

    class Closed(io.StringIO):
        def write(self, value):
            raise BrokenPipeError("SSH disconnected")

    def stop(*args):
        raise Stop(1, "delivery unconfirmed")

    monkeypatch.setattr(cli, "_validate", lambda *args: launch)
    monkeypatch.setattr(cli, "_launch", stop)
    monkeypatch.setattr("sys.stderr", Closed())
    assert cli.run([]) == (1, True)


@pytest.mark.parametrize("entry", [cli.main, up.main])
def test_undeclared_alias_never_uses_default_ssh_identity(monkeypatch, entry):
    """Bug: an undeclared alias falls back to the user's default keys and known hosts."""
    from slopmeister.errors import UsageError

    def forbidden(*args, **kwargs):
        pytest.fail("undeclared alias reached SSH")

    monkeypatch.setattr(subprocess, "run", forbidden)
    with pytest.raises(UsageError, match="not declared"):
        entry(["~/repo", "example-client", "example-client-one", "--host", "otherbox"])


def test_unexpected_failure_after_open_reports_that_a_worker_may_be_live(monkeypatch, capsys):
    """An unexpected failure must not roll back resources beneath a possible worker."""
    from slopmeister.launch.model import Launch

    launch = Launch("example-client", "example-client-one", "/repo")

    def fail(current, prepared):
        current.open_attempted = True
        raise RuntimeError("after open")

    monkeypatch.setattr(cli, "_validate", lambda argv, worktree_file: launch)
    monkeypatch.setattr(cli, "_launch", fail)
    assert cli.run([]) == (1, True)
    assert "RuntimeError: after open" in capsys.readouterr().err
    launch.open_attempted = False
    monkeypatch.setattr(
        cli, "_launch", lambda current, prepared: (_ for _ in ()).throw(RuntimeError("before open"))
    )
    with pytest.raises(RuntimeError, match="before open"):
        cli.run([])


def unsafe_route(home, unsafe):
    """Give another account write access to one place on the way to the route file."""
    config = home / ".ssh/slopmeister-remote.conf"
    if unsafe in ("file", "group-file"):
        config.chmod(0o666 if unsafe == "file" else 0o660)
        return
    if unsafe in ("folder", "home"):
        (config.parent if unsafe == "folder" else home).chmod(0o775)
        return
    # A link target in an open folder, or a link inside one that leads to a private file.
    safe, shared = home / "safe", home / "shared"
    safe.mkdir(mode=0o700)
    shared.mkdir()
    shared.chmod(0o777)
    (safe / "route.conf").write_text(config.read_text())
    (safe / "route.conf").chmod(0o600)
    if unsafe == "link-target":
        (shared / "route.conf").write_text(config.read_text())
    else:
        (shared / "route.conf").symlink_to(safe / "route.conf")
    config.unlink()
    config.symlink_to(shared / "route.conf")


@pytest.mark.parametrize(
    "unsafe", ["file", "group-file", "folder", "home", "link-target", "middle-link"]
)
def test_route_another_account_can_write_never_reaches_ssh(monkeypatch, tmp_path, unsafe):
    """Bug: OpenSSH skips its permission check for -F, so another account could move the route."""
    from slopmeister.errors import UsageError

    # The test account's own group counts as shared here, so a group-writable folder is unsafe.
    monkeypatch.setattr(remote_ssh, "_private_group", lambda gid: False)
    unsafe_route(tmp_path, unsafe)

    def forbidden(*args, **kwargs):
        pytest.fail("an unsafe route reached SSH")

    monkeypatch.setattr(subprocess, "run", forbidden)
    with pytest.raises(UsageError, match="unsafe SSH route"):
        cli.main(["~/repo", "example-client", "example-client-one", "--host", "remote-box"])


def test_route_through_private_links_reaches_ssh(tmp_path):
    """A route kept elsewhere by the owner through links stays usable."""
    from slopmeister.session import remote_ssh

    config = tmp_path / ".ssh/slopmeister-remote.conf"
    safe = tmp_path / "dotfiles/ssh"
    safe.mkdir(parents=True, mode=0o700)
    safe.parent.chmod(0o700)
    (safe / "route.conf").write_text(config.read_text())
    (safe / "route.conf").chmod(0o600)
    config.unlink()
    config.symlink_to("../dotfiles/ssh/route.conf")
    assert remote_ssh.argv(tmp_path, "remote-box", "true")[-2] == "remote-box"


@pytest.mark.parametrize("mode,safe", [(0o700, True), (0o777, False)])
def test_linked_home_checks_the_folder_that_holds_its_target(tmp_path, mode, safe):
    """Bug: with a linked home, an account that could write the target's folder passed."""
    from slopmeister.session import remote_ssh

    real = tmp_path / "data/home"
    real.parent.mkdir(mode=0o700)
    (tmp_path / ".ssh").rename(real.parent / ".ssh-moved")
    real.mkdir(mode=0o700)
    (real.parent / ".ssh-moved").rename(real / ".ssh")
    real.parent.chmod(mode)
    home = tmp_path / "home"
    home.symlink_to("data/home")
    if safe:
        assert remote_ssh.argv(home, "remote-box", "true")[-2] == "remote-box"
        return
    with pytest.raises(ValueError, match="unsafe SSH route"):
        remote_ssh.argv(home, "remote-box", "true")


def test_missing_route_folder_names_the_route_file(tmp_path):
    """Bug: on a fresh workstation the error named only the missing .ssh folder."""
    import shutil

    from slopmeister.session import remote_ssh

    shutil.rmtree(tmp_path / ".ssh")
    with pytest.raises(FileNotFoundError, match="slopmeister-remote.conf"):
        remote_ssh.argv(tmp_path, "remote-box", "true")


def test_custody_walk_refuses_a_file_that_does_not_exist_yet(tmp_path):
    """Bug: a missing entry passed, so a file another account created there later was read."""
    from slopmeister.session import remote_ssh

    with pytest.raises(FileNotFoundError, match="missing expect file"):
        remote_ssh.private(tmp_path, Path("later/expect.json"), "expect file")


@pytest.mark.parametrize("line", ["Include ~/shared/route.conf", "  include=~/shared/route.conf"])
def test_route_that_includes_another_file_never_reaches_ssh(tmp_path, line):
    """Bug: an included file escaped the custody check, and OpenSSH applied its settings."""
    from slopmeister.session import remote_ssh

    config = tmp_path / ".ssh/slopmeister-remote.conf"
    config.write_text(config.read_text() + line + "\n")
    with pytest.raises(ValueError, match="must not include another file"):
        remote_ssh.argv(tmp_path, "remote-box", "true")


def test_route_that_is_a_named_pipe_is_refused_without_blocking(tmp_path):
    """Bug: a named pipe at the route path held the client before the SSH timeout started."""
    import os
    import threading

    from slopmeister.session import remote_ssh

    config = tmp_path / ".ssh/slopmeister-remote.conf"
    config.unlink()
    os.mkfifo(config, 0o600)
    errors = []

    def route():
        try:
            remote_ssh.argv(tmp_path, "remote-box", "true")
        except ValueError as error:
            errors.append(str(error))

    worker = threading.Thread(target=route, daemon=True)
    worker.start()
    worker.join(5)
    if worker.is_alive():
        # A blocked reader waits in open, so a writer releases it and the test can end.
        os.close(os.open(config, os.O_WRONLY | os.O_NONBLOCK))
        worker.join(5)
    assert errors == [f"{config} is not a regular file"]


def test_link_another_account_owns_is_refused(tmp_path, monkeypatch):
    """Bug: in a shared sticky folder, the owner of a link could point it elsewhere later."""
    import os
    from pathlib import Path

    from slopmeister.session import remote_ssh

    config = tmp_path / ".ssh/slopmeister-remote.conf"
    safe = tmp_path / "safe"
    safe.mkdir(mode=0o700)
    (safe / "route.conf").write_text(config.read_text())
    (safe / "route.conf").chmod(0o600)
    config.unlink()
    config.symlink_to(safe / "route.conf")
    real = Path.lstat

    def foreign(path):
        info = real(path)
        if path != config:
            return info
        return os.stat_result((*info[:4], os.getuid() + 1, *info[5:]))

    monkeypatch.setattr(Path, "lstat", foreign)
    with pytest.raises(ValueError, match="another account owns the link"):
        remote_ssh.argv(tmp_path, "remote-box", "true")


@pytest.mark.parametrize(
    "members,other_primary,private",
    [([], False, True), (["me"], False, True), (["guest"], False, False), ([], True, False)],
    ids=["no-members", "only-me", "another-member", "another-primary"],
)
def test_only_a_group_of_this_account_alone_counts_as_private(
    monkeypatch, members, other_primary, private
):
    """Bug: group write was refused even in a user private group, where it grants nobody else."""
    me = SimpleNamespace(pw_name="me", pw_uid=os.getuid(), pw_gid=4242)
    guest = SimpleNamespace(
        pw_name="guest", pw_uid=os.getuid() + 1, pw_gid=4242 if other_primary else 1
    )
    monkeypatch.setattr(remote_ssh.pwd, "getpwuid", lambda uid: me)
    monkeypatch.setattr(remote_ssh.pwd, "getpwall", lambda: [me, guest])
    monkeypatch.setattr(remote_ssh.grp, "getgrgid", lambda gid: SimpleNamespace(gr_mem=members))
    assert remote_ssh._private_group(4242) is private
    assert remote_ssh._private_group(1) is False
