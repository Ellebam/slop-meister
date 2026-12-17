"""Use a private installation. No real manager, automations, workers or board."""

import datetime
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import socketserver
import subprocess
import sys
import tempfile
import threading
import time


class Board(socketserver.StreamRequestHandler):
    def handle(self):
        requests.append(json.loads(self.rfile.readline()))
        self.wfile.write(b'{"number":20,"url":"https://example.invalid"}\n')


def worker(*args):
    p = subprocess.run(
        [sys.argv[1], "--json", "worker", *args], cwd=bot, env=env, timeout=12, capture_output=True
    )
    assert p.returncode == 0, (p.stdout, p.stderr)
    return json.loads(p.stdout)["result"]


with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    home = Path(tmp).resolve()
    bot = home / ".orca/bots/demo"
    bot.mkdir(parents=True)
    (bot / "bot.json").write_text('{"id":"demo"}')
    work = home / "demo"
    work.mkdir()
    notes = work / "demo-NOTES.md"
    # Debug symbols can put a test build over the release reader's 128 MiB limit.
    binary = home / "slop"
    shutil.copyfile(sys.argv[1], binary)
    if binary.stat().st_size > 128 * 1024 * 1024:
        subprocess.run(["strip", "-S", binary], check=True, timeout=30)
    pin = hashlib.sha256(binary.read_bytes()).hexdigest()
    data = home / ".local/share/slop"
    installed = data / "releases" / pin / "slop"
    installed.parent.mkdir(parents=True)
    binary.rename(installed)
    installed.chmod(0o700)
    (data / "current").symlink_to("releases/" + pin)
    session = "00000000-0000-0000-0000-000000000001"
    agent = dict(
        agentType="codex", orcaSessionId=session, hasLivePty=True, state="working", agentWait=None
    )
    record = dict(truncated=False, worktrees=[dict(path=str(work), agents=[agent])])
    env = dict(
        PATH=os.environ["PATH"],
        HOME=str(home),
        TEST_CALLS=str(home / "calls"),
        XDG_STATE_HOME=str(home),
        ORCA_AGENT_SESSION_ID="chat",
        TEST_WORKERS=json.dumps(record),
        PLOT_SESSION_ORCA=str(Path(__file__).with_name("orca").resolve()),
    )
    for reason, waiting in [("review", True), ("none", False)]:
        notes.write_text(f"Context recovery owner: host:local\n- Waiting on: {reason}\n")
        assert worker("activity", str(work))[str(work)]["waiting"] is waiting
    folder = bot / ".slopmeister-tmp/worker-watch"
    path = home / "slopmeister/board/agent.sock"
    path.parent.mkdir(parents=True, mode=0o700)
    requests = []
    with socketserver.UnixStreamServer(str(path), Board) as board:
        threading.Thread(target=board.serve_forever, daemon=True).start()
        try:
            nudged = str(int(time.time() * 1000) - 16 * 60000)
            watch = worker(
                "watch", "--run", "bot:Demo", "--member", "local", str(work), session, nudged
            )
            assert watch == {"watch": "armed", "active": 1}
            for _ in range(120):
                if (folder / "due.json").exists():
                    break
                time.sleep(0.05)
            assert len(requests) == 1 and requests[0]["run"] == "bot:Demo", (
                requests,
                (home / "calls").read_text(),
            )
            due = json.loads((folder / "due.json").read_text())
            assert (
                due["workers"][0]["review"] == "escalate"
                and due["workers"][0]["board"]["number"] == 20
            )
            calls = (home / "calls").read_text()
            assert worker("watch-ensure") == {"watch": "alive", "active": 1}
            assert calls == (home / "calls").read_text()
        finally:
            assert worker("watch", "--run", "bot:Demo")["active"] == 0
            board.shutdown()
        with (folder / "timer-chat").open() as lease:
            for _ in range(70):
                try:
                    fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    time.sleep(0.05)
            else:
                raise AssertionError("timer still armed")
        assert not (folder / "due.json").exists()
    # A missing worktree alone cannot distinguish harvest from an unavailable host.
    record["worktrees"] = []
    env["TEST_WORKERS"] = json.dumps(record)
    work.rename(home / "retired")
    roster = folder / "roster.json"
    args = ["watch", "--run", "bot:Demo", "--member", "local", str(work), session]
    try:
        stalls = folder / "stalls.json"
        before = stalls.read_bytes()
        worker(*args, "0")
        for _ in range(80):
            if stalls.read_bytes() != before:
                break
            time.sleep(0.05)
        assert stalls.read_bytes() != before
        assert json.loads(roster.read_text())["workers"]
        state = home / ".local/state/slop"
        (state / "launch-refs").mkdir(mode=0o700)
        index = state / "launch-index.json"
        index.write_text('{"version":1,"refs":{}}')
        index.chmod(0o600)
        assert worker("activity", str(work))[str(work)] == {"retired": True}
        worker(*args, "1")
        for _ in range(80):
            if not json.loads(roster.read_text())["workers"]:
                break
            time.sleep(0.05)
        assert not json.loads(roster.read_text())["workers"], "harvest left the worker enrolled"
    finally:
        worker("watch", "--run", "bot:Demo")

    # Stalled CI watch: restart once (also with Waiting on: CI), alert once if restart stalls,
    # and never restart running CI, shipping=deny, or GitLab projects.
    def wait_timer_stop():
        with (folder / "timer-chat").open() as lease:
            for _ in range(70):
                try:
                    fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    time.sleep(0.05)
            else:
                raise AssertionError("timer still armed")

    def iso_ago(minutes):
        dt = datetime.datetime.now(datetime.UTC) - datetime.timedelta(minutes=minutes)
        return dt.strftime("%Y-%m-%dT%H:%M:%SZ")

    def make_repo(name, remote, shipping="allow", waiting="CI"):
        repo = home / name
        repo.mkdir()
        git_env = {
            "PATH": os.environ["PATH"],
            "HOME": str(home),
            "GIT_AUTHOR_NAME": "Test",
            "GIT_AUTHOR_EMAIL": "t@example.invalid",
            "GIT_COMMITTER_NAME": "Test",
            "GIT_COMMITTER_EMAIL": "t@example.invalid",
        }
        for cmd in [
            ["git", "init", "-b", "task-1"],
            ["git", "remote", "add", "origin", remote],
        ]:
            subprocess.run(cmd, cwd=repo, env=git_env, check=True, capture_output=True)
        (repo / "README.md").write_text("hi\n")
        subprocess.run(["git", "add", "README.md"], cwd=repo, env=git_env, check=True)
        subprocess.run(
            ["git", "commit", "-m", "init"], cwd=repo, env=git_env, check=True, capture_output=True
        )
        head = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=repo, env=git_env, text=True
        ).strip()
        (repo / f"{name}-NOTES.md").write_text(
            f"Context recovery owner: host:local\n- Waiting on: {waiting}\n"
        )
        cfg = repo / ".git/slopmeister-config"
        cfg.mkdir(mode=0o700)
        cfg.chmod(0o700)
        state_file = cfg / "state.json"
        state_file.write_text(
            json.dumps(
                dict(
                    version=3,
                    worktree=str(repo),
                    directory=False,
                    proof_owner=None,
                    shipping=shipping,
                    ship_target=dict(branch="task-1", remote=remote),
                )
            )
        )
        state_file.chmod(0o600)
        return repo, head

    fake_bin = home / "fake-bin"
    fake_bin.mkdir()
    writes_log = home / "ci-writes.log"
    gh_state = home / "gh-state.json"
    glab_state = home / "glab-state.json"
    (fake_bin / "gh").write_text(
        """#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
args = sys.argv[1:]
method = args[args.index("--method") + 1]
path = args[-1]
state_path = Path(os.environ["TEST_GH_STATE"])
log_path = Path(os.environ["TEST_CI_WRITES"])
state = json.loads(state_path.read_text())
if method == "GET" and "/actions/runs?" in path:
    print(json.dumps({"workflow_runs": state["runs"]}))
elif method == "GET" and "/jobs" in path:
    rid = int(path.split("/actions/runs/")[1].split("/")[0])
    jobs = state["jobs"].get(str(rid), [])
    print(json.dumps({"total_count": len(jobs), "jobs": jobs}))
elif method == "GET" and "/actions/runs/" in path:
    rid = int(path.split("/actions/runs/")[1])
    run = next(r for r in state["runs"] if r["id"] == rid)
    if state.get("preflight_start") == rid:
        run["status"] = "in_progress"
        state["preflight_start"] = None
        state_path.write_text(json.dumps(state))
    print(json.dumps(run))
elif method == "POST" and path.endswith("/cancel"):
    rid = int(path.split("/actions/runs/")[1].split("/")[0])
    with log_path.open("a") as f:
        f.write(f"cancel {rid}\\n")
    for r in state["runs"]:
        if r["id"] == rid:
            r["status"] = "completed"
            r["conclusion"] = "cancelled"
    state_path.write_text(json.dumps(state))
    print("{}")
elif method == "POST" and path.endswith("/rerun"):
    rid = int(path.split("/actions/runs/")[1].split("/")[0])
    with log_path.open("a") as f:
        f.write(f"rerun {rid}\\n")
    for r in state["runs"]:
        if r["id"] == rid:
            r["status"] = "queued"
            r["conclusion"] = None
            r["run_attempt"] = 2
            r["run_started_at"] = state["rerun_started_at"]
    state_path.write_text(json.dumps(state))
    print("{}")
else:
    sys.exit(1)
"""
    )
    (fake_bin / "gh").chmod(0o755)
    (fake_bin / "glab").write_text(
        """#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
args = sys.argv[1:]
method = args[args.index("--method") + 1]
path = args[-1]
state = json.loads(Path(os.environ["TEST_GLAB_STATE"]).read_text())
if method != "GET":
    with Path(os.environ["TEST_CI_WRITES"]).open("a") as f:
        f.write(f"glab-{method} {path}\\n")
    sys.exit(1)
if "/pipelines?" in path:
    print(json.dumps(state["pipelines"]))
elif "/jobs" in path:
    pid = int(path.split("/pipelines/")[1].split("/")[0])
    print(json.dumps(state["jobs"].get(str(pid), [])))
else:
    sys.exit(1)
"""
    )
    (fake_bin / "glab").chmod(0o755)
    env["PATH"] = f"{fake_bin}:{env['PATH']}"
    env["TEST_GH_STATE"] = str(gh_state)
    env["TEST_GLAB_STATE"] = str(glab_state)
    env["TEST_CI_WRITES"] = str(writes_log)

    def gh_run(rid, head, status="queued", minutes=11, started_job=False):
        ts = iso_ago(minutes)
        job = (
            dict(
                status="in_progress",
                created_at=ts,
                started_at=ts,
                runner_id=9,
                runner_name="r1",
                steps=[{"name": "test"}],
            )
            if started_job
            else dict(
                status="queued",
                created_at=ts,
                started_at=ts,
                runner_id=0,
                runner_name=None,
                steps=[],
            )
        )
        return (
            dict(
                id=rid,
                status=status,
                conclusion=None,
                run_attempt=1,
                head_branch="task-1",
                head_sha=head,
                created_at=iso_ago(minutes + 5),
                run_started_at=ts,
                repository=dict(full_name="Ellebam/slop-meister"),
                head_repository=dict(full_name="Ellebam/slop-meister"),
            ),
            [job],
        )

    # 1) Restart once when no job started after 10 minutes, also when Waiting on: CI.
    wait_timer_stop()
    repo_gh, head_gh = make_repo("ci-gh", "git@github.com:Ellebam/slop-meister.git", "allow", "CI")
    act_gh = worker("activity", str(repo_gh))[str(repo_gh)]
    assert (
        act_gh["waiting"] is True
        and act_gh["ci"]["shipping"] is True
        and act_gh["ci"]["head"] == head_gh
    ), act_gh
    done_agent = dict(
        agentType="codex",
        orcaSessionId=session,
        hasLivePty=True,
        state="done",
        agentWait=None,
        lastAssistantMessage="waiting on CI",
        stateStartedAt=int(time.time() * 1000) - 60000,
    )
    env["TEST_WORKERS"] = json.dumps(
        dict(truncated=False, worktrees=[dict(path=str(repo_gh), agents=[done_agent])])
    )
    run1, jobs1 = gh_run(1001, head_gh, "queued", 11, False)
    gh_state.write_text(
        json.dumps(dict(runs=[run1], jobs={"1001": jobs1}, rerun_started_at=iso_ago(1)))
    )
    writes_log.write_text("")
    try:
        worker("watch", "--run", "bot:Demo", "--member", "local", str(repo_gh), session, "0")
        for _ in range(120):
            lines = writes_log.read_text().splitlines()
            if len(lines) >= 2:
                break
            time.sleep(0.1)
        assert writes_log.read_text().splitlines() == ["cancel 1001", "rerun 1001"], (
            writes_log.read_text()
        )
        assert not (folder / "due.json").exists(), "first restart should not alert manager"

        # 2) Restarted CI still does not start after 10 minutes: one alert, no second restart.
        for _ in range(40):
            stalls_data = json.loads((folder / "stalls.json").read_text())
            if stalls_data["workers"][0]["stall"][-1]["runs"].get("1001", {}).get("restarted_at"):
                break
            time.sleep(0.05)
        stalls_data["workers"][0]["stall"][-1]["runs"]["1001"]["restarted_at"] -= 11 * 60000
        (folder / "stalls.json").write_text(json.dumps(stalls_data))
        state2 = json.loads(gh_state.read_text())
        state2["runs"][0]["run_started_at"] = iso_ago(11)
        gh_state.write_text(json.dumps(state2))
        worker("watch", "--run", "bot:Demo", "--member", "local", str(repo_gh), session, "1")
        for _ in range(120):
            if (folder / "due.json").exists():
                break
            time.sleep(0.05)
        due = json.loads((folder / "due.json").read_text())
        assert len(due["workers"]) == 1 and due["workers"][0]["review"] == "ci-stalled", due
        assert due["workers"][0]["runs"][0]["id"] == 1001
        assert due["workers"][0]["runs"][0]["reason"] == "restarted-stalled", due
        assert writes_log.read_text().splitlines() == ["cancel 1001", "rerun 1001"]
        # Once CI starts running, the resolved ci-stalled notice is cleared from due.json.
        run_started, jobs_started = gh_run(1001, head_gh, "in_progress", 1, True)
        run_started["run_attempt"] = 2
        gh_state.write_text(
            json.dumps(
                dict(runs=[run_started], jobs={"1001": jobs_started}, rerun_started_at=iso_ago(1))
            )
        )
        worker("watch", "--run", "bot:Demo", "--member", "local", str(repo_gh), session, "2")
        for _ in range(80):
            if not (folder / "due.json").exists():
                break
            time.sleep(0.05)
        assert not (folder / "due.json").exists(), "resolved CI alert must clear from due.json"
    finally:
        worker("watch", "--run", "bot:Demo")
        wait_timer_stop()

    # 3) Negative tests: running CI, shipping=deny (alert only), and GitLab (alert only).
    writes_log.write_text("")
    run_ok, jobs_ok = gh_run(2001, head_gh, "queued", 15, True)
    gh_state.write_text(
        json.dumps(dict(runs=[run_ok], jobs={"2001": jobs_ok}, rerun_started_at=iso_ago(1)))
    )
    try:
        before = (folder / "stalls.json").read_bytes()
        worker("watch", "--run", "bot:Demo", "--member", "local", str(repo_gh), session, "0")
        for _ in range(80):
            if (folder / "stalls.json").read_bytes() != before:
                break
            time.sleep(0.05)
        assert writes_log.read_text() == ""
        assert not (folder / "due.json").exists()
    finally:
        worker("watch", "--run", "bot:Demo")
        wait_timer_stop()

    repo_deny, head_deny = make_repo(
        "ci-deny", "git@github.com:Ellebam/slop-meister.git", "deny", "CI"
    )
    env["TEST_WORKERS"] = json.dumps(
        dict(truncated=False, worktrees=[dict(path=str(repo_deny), agents=[done_agent])])
    )
    run_d, jobs_d = gh_run(2002, head_deny, "queued", 12, False)
    gh_state.write_text(
        json.dumps(dict(runs=[run_d], jobs={"2002": jobs_d}, rerun_started_at=iso_ago(1)))
    )
    try:
        worker("watch", "--run", "bot:Demo", "--member", "local", str(repo_deny), session, "0")
        for _ in range(100):
            if (folder / "due.json").exists():
                break
            time.sleep(0.05)
        due = json.loads((folder / "due.json").read_text())
        assert due["workers"][0]["review"] == "ci-stalled"
        assert due["workers"][0]["runs"][0]["reason"] == "shipping-denied"
        assert writes_log.read_text() == ""
    finally:
        worker("watch", "--run", "bot:Demo")
        wait_timer_stop()

    repo_gl, head_gl = make_repo(
        "ci-gl", "https://gitlab.example.test/team/repo.git", "allow", "CI"
    )
    env["TEST_WORKERS"] = json.dumps(
        dict(truncated=False, worktrees=[dict(path=str(repo_gl), agents=[done_agent])])
    )
    glab_state.write_text(
        json.dumps(
            dict(
                pipelines=[
                    dict(
                        id=3001, ref="task-1", sha=head_gl, status="pending", created_at=iso_ago(12)
                    )
                ],
                jobs={"3001": [dict(id=4001, status="pending", started_at=None)]},
            )
        )
    )
    try:
        worker("watch", "--run", "bot:Demo", "--member", "local", str(repo_gl), session, "0")
        for _ in range(100):
            if (folder / "due.json").exists():
                break
            time.sleep(0.05)
        due = json.loads((folder / "due.json").read_text())
        assert due["workers"][0]["review"] == "ci-stalled"
        assert due["workers"][0]["runs"][0]["reason"] == "gitlab"
        assert writes_log.read_text() == ""
    finally:
        worker("watch", "--run", "bot:Demo")
        wait_timer_stop()

    # 3d) Job starts before cancel preflight: no cancel sent, external cancel triggers no rerun.
    writes_log.write_text("")
    env["TEST_WORKERS"] = json.dumps(
        dict(truncated=False, worktrees=[dict(path=str(repo_gh), agents=[done_agent])])
    )
    run_ext, jobs_ext = gh_run(2003, head_gh, "queued", 12, False)
    gh_state.write_text(
        json.dumps(
            dict(
                runs=[run_ext],
                jobs={"2003": jobs_ext},
                rerun_started_at=iso_ago(1),
                preflight_start=2003,
            )
        )
    )
    try:
        worker("watch", "--run", "bot:Demo", "--member", "local", str(repo_gh), session, "0")
        for _ in range(80):
            if json.loads(gh_state.read_text()).get("preflight_start") is None:
                break
            time.sleep(0.05)
        assert writes_log.read_text() == "", writes_log.read_text()
        state_ext = json.loads(gh_state.read_text())
        state_ext["runs"][0]["status"] = "completed"
        state_ext["runs"][0]["conclusion"] = "cancelled"
        gh_state.write_text(json.dumps(state_ext))
        worker("watch", "--run", "bot:Demo", "--member", "local", str(repo_gh), session, "1")
        for _ in range(40):
            if writes_log.read_text():
                break
            time.sleep(0.05)
        assert writes_log.read_text() == "", (
            f"external cancel must not trigger rerun: {writes_log.read_text()}"
        )
    finally:
        worker("watch", "--run", "bot:Demo")
        wait_timer_stop()
