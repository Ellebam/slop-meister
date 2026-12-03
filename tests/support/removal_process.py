import json
import os
from pathlib import Path
import shlex
import subprocess
import time

from slopmeister.install.workspace import lock_service_actions
from slopmeister.removal import remove_tree
from slopmeister.session.verify import snapshot as delivery_snapshot
from tests.support.repos import GIT_ENV, git, scratch_repo

ROOT = Path(__file__).resolve().parents[2]
REPORT = (
    "**Result** The task is unfinished.\n"
    "**Proven** Keep the draft, slot and claim.\n"
    "**Your move** Finish the draft. Keep $(false) and $HOME literal.\n"
)
WORKER = (
    """while [ ! -e "$GO" ]; do /bin/sleep 0.1; done
/bin/sleep 300 &
echo $! > "$CHILD"
/bin/sh -c 'cd "$REPO" && "$CLI" workspace-remove --self -- "$WORKSPACE"' \\
  <<'HARVEST_REPORT' > "$OUT" 2>&1
"""
    + REPORT
    + """HARVEST_REPORT
wait
"""
)
# An Orca double with one open tab and the folder $TAB. It lists the tab until a close names it.
ORCA = """reply() { echo '{"ok":true,"result":{'"$1"'}}'; }
case "$1 $2" in
"status --json") reply '"app":{"running":true},"runtime":{"reachable":true}' ;;
"terminal list")
  [ -e "$CLOSED" ] || row='{"handle":"term_fixture","worktreePath":"'"$TAB"'"}'
  reply '"truncated":false,"terminals":['"$row"']' ;;
"terminal close") echo "$4" > "$CLOSED"; reply ;;
"repo list") reply '"repos":[{"id":"setup_fixture","path":"'"$TAB"'"}]' ;;
"project setup-delete") echo "$4" > "$DROPPED"; reply ;;
esac"""


def _until(check):
    deadline = time.monotonic() + 30
    while not check():
        assert time.monotonic() < deadline, "cleanup did not finish"
        time.sleep(0.1)


def _ps(pid, column):
    result = subprocess.run(["ps", "-p", str(pid), "-o", column], capture_output=True, text=True)
    return result.stdout.strip()


def _worker(path, env, script, kind="claude"):
    link = Path(env["TEST_ROOT"]) / f"standin-{path.name}/{kind}"
    link.parent.mkdir()
    link.symlink_to("/bin/bash")
    command = f"exec -a {kind} " + shlex.join([str(link), "-c", script])
    process = subprocess.Popen(
        ["/bin/bash", "-c", command], cwd=path, env=env, stdin=subprocess.PIPE
    )
    _until(lambda: _ps(process.pid, "comm=") == kind)
    return process


def _world(tmp_path):
    repo = scratch_repo(tmp_path / "main")
    git(repo, "worktree", "add", "-q", "-b", "scratch", ".worktrees/scratch")
    path = repo / ".worktrees/scratch"
    metadata = repo / ".git/worktrees/scratch/slopmeister-config"
    metadata.mkdir()
    (metadata / "issue.json").write_text(json.dumps({"phase": "closed", "issue": 7}))
    with (repo / ".git/info/exclude").open("a") as stream:
        stream.write(".claude\n.codex\n")
    for native in (".claude", ".codex"):
        action = path / native / "service-actions/jira-read"
        action.mkdir(parents=True)
        (action / "entry.py").touch()
    lock_service_actions(path, True)
    delivered = delivery_snapshot(path, [".claude", ".codex"])
    (metadata / "state.json").write_text(json.dumps({"plot": "slopmeister", "files": delivered}))
    other = tmp_path / "neighbour"
    other.mkdir()
    env = {
        **os.environ,
        **GIT_ENV,
        "TEST_ROOT": str(tmp_path),
        "REPO": str(repo),
        "WORKSPACE": str(path),
        "CLI": str(ROOT / "bin/slopmeister"),
        **{key: str(tmp_path / key.lower()) for key in ("GO", "CHILD", "OUT")},
        "PLOT_SESSION_STATE_DIR": str(tmp_path / "logs"),
        "SLOT_STATE_DIR": str(tmp_path / "slots"),
    }
    return repo, path, env, other


def _stop_owned(worker, neighbour, env):
    for process in (worker, neighbour):
        if process.poll() is None:
            process.kill()
        process.wait()
    if Path(env["CHILD"]).exists():
        pid = int(Path(env["CHILD"]).read_text())
        if _ps(pid, "stat=") not in ("", "Z"):
            os.kill(pid, 15)
    remove_tree(Path(env["TEST_ROOT"]))
