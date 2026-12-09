"""agy occupancy: the worker counts, its servers and its startup update check do not."""

import subprocess

from slopmeister.threads import occupants

WORKTREE = "/work/repo/.worktrees/demo"
AGY = "/home/u/.local/bin/agy"
PROCESSES = {
    101: (AGY, f"{AGY} --settings {{}} -i kickoff", WORKTREE),
    102: (AGY, f"{AGY} --bg-updater --app_data_dir=antigravity-cli", WORKTREE),
    103: (AGY, f"{AGY} --version", WORKTREE),
    104: (AGY, f"{AGY} acp", WORKTREE),
    105: (AGY, f"{AGY} remote-control", WORKTREE),
    106: (AGY, f"{AGY} -i --version", f"{WORKTREE}/sub"),
}


def _run(args):
    def done(out):
        return subprocess.CompletedProcess(args, 0, out, "")

    if args[:3] == ["ps", "-ww", "-axo"]:
        return done("".join(f"{pid} ttys001 {row[0]}\n" for pid, row in PROCESSES.items()))
    pids = [int(pid) for pid in args[args.index("-p") + 1].split(",")]
    if args[0] == "lsof":
        return done("".join(f"p{pid}\nfcwd\nn{PROCESSES[pid][2]}\n" for pid in pids))
    if args[-1] == "pid=,args=":
        return done("".join(f"{pid} {PROCESSES[pid][1]}\n" for pid in pids))
    return done("".join(f"{pid} S Mon Jan 1 {PROCESSES[pid][0]}\n" for pid in pids))


def test_only_agy_workers_occupy_the_worktree(monkeypatch):
    """Bug: agy's update check or a server reads as a second worker and blocks the launch."""
    monkeypatch.setattr(occupants, "run", _run)
    monkeypatch.setattr(occupants.os.path, "realpath", lambda path: path)
    found = {p.pid: p for p in occupants.processes(WORKTREE, None)}
    assert sorted(found) == [101, 106]
    assert all(p.kind == "agy" and p.inside for p in found.values())
