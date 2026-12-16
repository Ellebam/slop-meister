"""Only the test's own unconfigured resume can receive the hook's stop signal."""

import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile


def status():
    result = subprocess.run(
        [sys.argv[1], "--json", "account", "status"],
        env=env,
        cwd=ws,
        capture_output=True,
        timeout=15,
    )
    assert result.returncode == 0, (result.stdout, result.stderr)
    return json.loads(result.stdout)["result"]["sessions"]


def resume(expected, *options):
    with subprocess.Popen(
        [client, "--resume", session, *options],
        env=env,
        cwd=ws,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    ) as parent:
        assert parent.stdout.readline() == b"ready\n"
        try:
            assert status() == [dict(workspace=str(ws), launchConfiguration=expected)]
        finally:
            stdout, stderr = parent.communicate(b"!" + payload, timeout=20)
        assert not stdout and not stderr, (stdout, stderr)
        return parent.returncode


os.umask(0o077)
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp).resolve()
    ws = home / "demo"
    config = ws / ".slopmeister-config"
    config.mkdir(parents=True)
    (config / "state.json").write_text(
        json.dumps(dict(task="demo", worktree=str(ws), manager_run="bot:Demo"))
    )
    session = "00000000-0000-4000-8000-000000000001"
    payload = json.dumps(
        dict(hook_event_name="SessionStart", source="resume", session_id=session)
    ).encode()
    file = (
        home / ".local/state/slop/launch" / (hashlib.sha256(str(ws).encode()).hexdigest() + ".json")
    )
    file.parent.mkdir(parents=True)
    identity = dict(
        workspace=str(ws),
        version=1,
        task="demo",
        state="confirmed",
        tool="claude",
        session_id=session,
    )
    file.write_text(json.dumps(identity))
    stopped = file.with_suffix(".stopped")
    calls = home / "calls"
    env = dict(
        HOME=str(home),
        PATH=os.environ["PATH"],
        CLAUDE_PROJECT_DIR=str(ws),
        TEST_CALLS=str(calls),
        PLOT_SESSION_ORCA=str(Path(__file__).with_name("orca").resolve()),
        TEST_SLOP=sys.argv[1],
        ORCA_TERMINAL_HANDLE="term_demo",
    )
    client = home / "claude"
    # A native executable gives ps the exact command name and arguments on both platforms.
    subprocess.run(
        ["cc", "-x", "c", "-o", client, "-"],
        check=True,
        input=b"""
#include <stdlib.h>
#include <unistd.h>
#include <sys/wait.h>
int main(void) {
    char c;
    write(1, "ready\\n", 6);
    if (read(0, &c, 1) != 1) return 1;
    pid_t pid = fork();
    if (pid == 0) {
        execl(getenv("TEST_SLOP"), "slop", "account", "stop", (char *)0);
        _exit(2);
    }
    int status;
    return pid < 0 || waitpid(pid, &status, 0) != pid || status != 0;
}
""",
    )
    assert resume("healthy", "--settings", ws / ".claude/access-settings.json") == 0
    assert not calls.exists() and not stopped.exists()
    assert resume("needs-redispatch") == -signal.SIGTERM
    assert status() == [dict(workspace=str(ws), launchConfiguration="needs-redispatch")]
    assert json.loads(stopped.read_text())["session_id"] == session
    assert stopped.stat().st_mode & 0o077 == 0
    (call,) = calls.read_text().splitlines()
    sent = json.loads(call)
    assert "Account resume stopped" in sent["args"] and "bot:Demo" in sent["args"]
    assert session in sent["body"]
    file.write_text(json.dumps(dict(identity, session_id=session[:-1] + "2")))
    assert status() == []
