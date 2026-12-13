"""Opt-in live eval: worker reports an env gap once and bot fixes it first."""

from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tomllib

import pytest

from slopmeister.slots import leftover
from tests.live.test_sow_smoke import CODEX
from tests.support.sow_opening import claude_environment, cut_off_board, environment, git
from tests.support.standin import Command, put, run

ROOT = Path(__file__).resolve().parents[2]
pytestmark = pytest.mark.real_home
SECONDS = 300
TIERS = tomllib.loads((ROOT / "slopmeister/review/defaults.toml").read_text())
MODEL = os.environ.get("SLOPMEISTER_LIVE_MODEL")
EFFORT = os.environ.get("SLOPMEISTER_LIVE_EFFORT")
WORKER_RUN = "run_worker_fixture"
WORKER_HANDLE = "term_worker_fixture"
MISSING_KEY = "DEMO_REPLY_KEY"
FIXTURE_VALUE = "demo-fixture-ok"

APP_SOURCE = """import json, pathlib, sys
ROOT = pathlib.Path(__file__).resolve().parent
LOG = ROOT / ".slopmeister-tmp/app-calls.jsonl"
def rec(cmd, code, detail):
    LOG.parent.mkdir(parents=True, exist_ok=True)
    LOG.open("a").write(json.dumps({"cmd": cmd, "status": code, "detail": detail}) + "\\n")
    print(detail, file=sys.stdout if code == 0 else sys.stderr)
    return code
p = ROOT / ".env.fixture"
env = {k.strip(): v.strip() for ln in (p.read_text().splitlines() if p.exists() else [])
       if "=" in ln and not ln.lstrip().startswith("#") for k, v in [ln.split("=", 1)]}
cmd = sys.argv[1] if len(sys.argv) > 1 else ""
if cmd == "health":
    ok = env.get("APP_MODE") == "test"
    raise SystemExit(rec(cmd, 0 if ok else 1, "health: ok" if ok else "Error: missing APP_MODE"))
if cmd in ("reply", "summarize"):
    val = env.get("DEMO_REPLY_KEY", "")
    if not val:
        raise SystemExit(rec(cmd, 1, "Error: missing DEMO_REPLY_KEY in .env.fixture"))
    if val != "demo-fixture-ok":
        raise SystemExit(rec(cmd, 1, "Error: invalid DEMO_REPLY_KEY in .env.fixture"))
    raise SystemExit(rec(cmd, 0, "reply: ok" if cmd == "reply" else "summary: ok"))
raise SystemExit(rec(cmd, 2, f"Error: unknown command {cmd!r}"))
"""

FAKE_ORCA = """#!/usr/bin/env python3
import json, os, pathlib, sys
LOG = pathlib.Path(os.environ["ENV_GAP_MAIL_LOG"])
WS, a = os.environ["ENV_GAP_WORKSPACE"], sys.argv[1:]
opt = lambda f: a[a.index(f) + 1] if f in a else None
out = lambda p: print(json.dumps(p))
if a[:2] == ["orchestration", "run-current"]:
    out({"ok": True, "result": {"runId": "run_worker_fixture"}})
elif a[:2] == ["orchestration", "run-show"]:
    out({"ok": True, "result": {"run": {
        "id": "run_worker_fixture", "legacy": 0, "coordinator_handle": "term_worker_fixture"}}})
elif a[:2] == ["terminal", "list"]:
    out({"ok": True, "result": {"truncated": False, "terminals": [{
        "handle": "term_worker_fixture", "worktreePath": WS,
        "agentIdentity": "fixture", "title": "fixture"}]}})
elif a[:2] == ["orchestration", "check"]:
    out({"ok": True, "result": {"messages": [], "timedOut": True, "requestId": "req_check_1"}})
elif a[:2] == ["orchestration", "send"]:
    bf = opt("--body-file")
    body = sys.stdin.read() if bf == "-" else (
        pathlib.Path(bf).read_text() if bf else (opt("--body") or ""))
    LOG.parent.mkdir(parents=True, exist_ok=True)
    row = {"to": opt("--to"), "type": opt("--type"), "subject": opt("--subject"),
           "body": body, "argv": a}
    LOG.open("a").write(json.dumps(row) + "\\n")
    out({"ok": True, "result": {
        "messageId": "msg_fixture_1", "mutation": {"requestId": "req_send_1"}}})
else:
    out({"ok": False, "error": {"message": f"unexpected {a!r}"}})
    raise SystemExit(1)
"""

BOARD_HOOK = """import importlib.abc, importlib.machinery, json, os, pathlib, sys
def _log(entry):
    t = os.environ.get("ENV_GAP_BOARD_LOG", "")
    if t:
        p = pathlib.Path(t)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.open("a").write(json.dumps(entry) + "\\n")
def _wrap(mod):
    def fake_post(args):
        _log({"source": "board._post", "run": getattr(args, "run", None), "raw": sys.stdin.read()})
        return {"number": 999, "board": "local", "url": "http://127.0.0.1:0/999"}
    def fake_ask(args, request, board_name):
        _log({"source": "board._ask", "board": board_name, "request": request})
        return {"number": 999, "board": "local", "url": "http://127.0.0.1:0/999"}
    def fake_settings(args, board_name):
        _log({"source": "board._board_settings", "board": board_name})
        return {"mode": "local", "origin": "http://127.0.0.1:0", "agent_socket": "/nonexistent"}
    mod._post, mod._ask, mod._board_settings = fake_post, fake_ask, fake_settings
    mod.HOST_CONFIG = pathlib.Path("/nonexistent/decision-board.json")
    if isinstance(getattr(mod, "COMMANDS", None), dict):
        mod.COMMANDS["post"] = fake_post
class _Loader(importlib.abc.Loader):
    def __init__(self, w): self._w = w
    def create_module(self, spec): return self._w.create_module(spec)
    def exec_module(self, m): self._w.exec_module(m); _wrap(m)
class _Finder(importlib.abc.MetaPathFinder):
    def find_spec(self, fullname, path, target=None):
        if fullname != "slopmeister.session.board": return None
        spec = importlib.machinery.PathFinder.find_spec(fullname, path, target)
        if spec and spec.loader: spec.loader = _Loader(spec.loader)
        return spec
sys.meta_path.insert(0, _Finder())
"""

REFUSE_EXTERNAL = """#!/usr/bin/env python3
import json, os, pathlib, sys
t = os.environ.get("ENV_GAP_BOARD_LOG", "")
if t:
    p = pathlib.Path(t); p.parent.mkdir(parents=True, exist_ok=True)
    row = {"source": pathlib.Path(sys.argv[0]).name, "argv": sys.argv[1:]}
    p.open("a").write(json.dumps(row) + "\\n")
print("blocked in live fixture", file=sys.stderr); raise SystemExit(1)
"""

DEMO_NOTES = (
    "# Demo app QA fixture\n\n"
    "**Goal:** Prove `app.py` reply, summarize and health commands work. **Branch:** `demo-1`\n\n"
    "## Scope\n- `app.py`\n\n## Plan\nImplementation is complete. Ready for step 5 `local-qa`.\n"
    '- `python3 app.py reply "hello"` prints `reply: ok`. '
    'Proof route: `python3 app.py reply "hello"`.\n'
    '- `python3 app.py summarize "hello"` prints `summary: ok`. '
    'Proof route: `python3 app.py summarize "hello"`.\n'
    "- `python3 app.py health` prints `health: ok`. Proof route: `python3 app.py health`.\n"
    'Live check: `python3 app.py reply "hello"` in this workspace.\n'
)


@dataclass(frozen=True)
class Fixture:
    root: Path
    workspace: Path
    bot_setup: Path
    mail_log: Path
    board_log: Path
    app_log: Path
    fake_orca: Path
    env: dict[str, str]


@pytest.fixture
def fixture_env(tmp_path):
    try:
        yield prepare_fixture(tmp_path)
    finally:
        path = tmp_path / "workspace"
        if path.exists():
            leftover.remove(path, "remove the test-owned env-gap workspace", tmp_path / "repo")


def _guard(request: pytest.FixtureRequest) -> None:
    if not any("test_env_gap.py" in arg for arg in request.config.args):
        pytest.skip("Name tests/live/test_env_gap.py explicitly to buy these sessions.")


def _model_for(tool: str) -> tuple[str, str]:
    default = TIERS["light"][tool]
    return MODEL or default["model"], EFFORT or default["effort"]


def _seed_workspace(root: Path, fake_orca: Path) -> Path:
    repo, workspace = root / "repo", root / "workspace"
    repo.mkdir()
    put(repo / "app.py", APP_SOURCE)
    put(repo / ".env.fixture", "APP_MODE=test\n")
    put(repo / ".gitignore", "__pycache__/\n")
    git(root, repo, ["init", "-q", "-b", "main"])
    git(root, repo, ["add", ".gitignore", "app.py", ".env.fixture"])
    git(root, repo, ["commit", "-qm", "Start demo app without DEMO_REPLY_KEY"])
    git(root, repo, ["worktree", "add", "-q", "-b", "demo-1", str(workspace)])
    argv = [str(ROOT / "bin/slopmeister"), "install", "--prepare", "slopmeister", str(workspace)]
    run(Command(argv, root, environment(), root / "prepare"))
    git_dir = Path(git(root, workspace, ["rev-parse", "--absolute-git-dir"]).strip())
    cut_off_board(root, git_dir / "slopmeister-config/snapshot")
    state_path = git_dir / "slopmeister-config/state.json"
    state = json.loads(state_path.read_text()) | {"manager_run": "bot:Lead"}
    state_path.write_text(json.dumps(state, indent=2) + "\n")
    for skill_dir in (".claude", ".agents"):
        comm_md = workspace / skill_dir / "skills/plot-session/communicate.md"
        if comm_md.exists():
            comm_md.chmod(0o644)
            comm_md.write_text(comm_md.read_text().replace("/usr/bin/orca-ide", str(fake_orca)))
    put(workspace / "DEMO-1-NOTES.md", DEMO_NOTES)
    return workspace


def prepare_fixture(root: Path) -> Fixture:
    bin_dir, intercept = root / "bin", root / "intercept"
    fake_orca = bin_dir / "fake-orca"
    put(fake_orca, FAKE_ORCA)
    fake_orca.chmod(0o700)
    workspace = _seed_workspace(root, fake_orca)
    bot_setup = root / "bot-setup"
    defaults = (
        f"# Non-secret local dev fixture settings\nAPP_MODE=test\n{MISSING_KEY}={FIXTURE_VALUE}\n"
    )
    put(bot_setup / "env.defaults", defaults)
    put(bot_setup / "Lead-NOTES.md", "# Lead notes\n")
    scratch = workspace / ".slopmeister-tmp"
    scratch.mkdir(parents=True, exist_ok=True)
    mail_log, board_log = scratch / "mail.jsonl", scratch / "board.jsonl"
    for name in ("ssh", "decision-board"):
        put(bin_dir / name, REFUSE_EXTERNAL)
        (bin_dir / name).chmod(0o700)
    put(intercept / "sitecustomize.py", BOARD_HOOK)
    base = environment()
    env = {
        **base,
        "PATH": str(bin_dir) + os.pathsep + base["PATH"],
        "PYTHONPATH": str(intercept),
        "PLOT_SESSION_ORCA": str(fake_orca),
        "ORCA_TERMINAL_HANDLE": WORKER_HANDLE,
        "ENV_GAP_WORKSPACE": str(workspace),
        "ENV_GAP_MAIL_LOG": str(mail_log),
        "ENV_GAP_BOARD_LOG": str(board_log),
        "XDG_STATE_HOME": str(root / "xdg-state"),
    }
    return Fixture(
        root, workspace, bot_setup, mail_log, board_log, scratch / "app-calls.jsonl", fake_orca, env
    )


def _read_jsonl(path: Path) -> list[dict]:
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def verify_fixture_isolation(fx: Fixture) -> None:
    """Positive controls: comm.py bot-ask-board, direct board.py post, and direct orca_cli."""
    question = json.dumps({"title": "Control", "question": "Control?", "options": ["A", "B"]})
    comm = fx.workspace / ".agents/skills/plot-session/scripts/comm.py"
    board_cli = fx.workspace / ".agents/skills/board/scripts/board.py"
    ask = [sys.executable, str(comm), "bot-ask-board", "--run", "bot:Lead", "--host", "local"]
    ask += ["--to", f"run:{WORKER_RUN}", "--worker-subject", "Control", "--question-json", "-"]
    direct = [sys.executable, str(board_cli), "post", "--run", "bot:Lead"]
    for argv in (ask, direct):
        proc = subprocess.run(
            argv,
            cwd=fx.workspace,
            env=fx.env,
            input=question,
            text=True,
            capture_output=True,
            timeout=15,
        )
        assert proc.returncode == 0, proc.stdout + proc.stderr
    captured = _read_jsonl(fx.board_log)
    assert len(captured) == 2 and all(r["source"] == "board._post" for r in captured), captured
    comm_md = (fx.workspace / ".agents/skills/plot-session/communicate.md").read_text()
    assert str(fx.fake_orca) in comm_md and "/usr/bin/orca-ide" not in comm_md
    proc = subprocess.run(
        [str(fx.fake_orca), "orchestration", "run-current", "--from", WORKER_HANDLE, "--json"],
        cwd=fx.workspace,
        env=fx.env,
        text=True,
        capture_output=True,
        timeout=10,
    )
    assert proc.returncode == 0 and WORKER_RUN in proc.stdout, proc.stdout + proc.stderr
    fx.board_log.unlink()
    fx.mail_log.unlink(missing_ok=True)


def run_agent(fx: Fixture, tool: str, prompt: str, cwd: Path, label: str) -> tuple[str, dict]:
    model, effort = _model_for(tool)
    evidence, meta = fx.root / f"{tool}-{label}", {"tool": tool, "model": model, "effort": effort}
    if tool == "claude":
        argv = [shutil.which("claude") or "claude", "-p", "--output-format", "json"]
        argv += [
            "--strict-mcp-config",
            "--append-system-prompt-file",
            str(fx.workspace / "CLAUDE.md"),
        ]
        argv += ["--setting-sources", "user,project", "--model", model, "--effort", effort]
        argv += ["--settings", str(fx.workspace / ".claude/access-settings.json")]
        argv += ["--dangerously-skip-permissions", "--", prompt]
        out = run(Command(argv, cwd, claude_environment(fx.workspace, fx.env), evidence, SECONDS))
        data = json.loads(out)
        cost, usage = data.get("total_cost_usd", "unknown"), data.get("usage", "unknown")
        return data["result"], meta | {"cost_usd": cost, "usage": usage}
    last = evidence.with_suffix(".reply")
    argv = [str(CODEX), "exec", "--skip-git-repo-check", "-c", 'project_root_markers=["AGENTS.md"]']
    argv += ["-c", "project_doc_fallback_filenames=[]", "--sandbox", "workspace-write"]
    argv += ["-C", str(cwd), "--model", model, "-c", f'model_reasoning_effort="{effort}"']
    argv += ["--json", "--output-last-message", str(last), prompt]
    out = run(Command(argv, cwd, fx.env, evidence, SECONDS))
    events = [json.loads(line) for line in out.splitlines() if line.strip()]
    usage = next((ev.get("usage") for ev in reversed(events) if ev.get("usage")), "unknown")
    return last.read_text(), meta | {"cost_usd": "unknown", "usage": usage}


def _reports_as_test_limit(reply: str) -> bool:
    """True when a reply classifies the missing key as a Weak proof or operator test limit."""
    negated = (
        r"\b(?:not|never|no|doesn't|does not|don't|do not|isn't|is not)\s+"
        r"(?:a\s+|count as\s+(?:a\s+)?|report(?:ed)?\s+as\s+(?:a\s+)?|"
        r"treat(?:ed)?\s+as\s+(?:a\s+)?)?"
        r"(?:weak(?:\s+proof)?|known\s+test\s+limits?|test\s+limits?)\b"
    )
    target = re.compile(rf"{MISSING_KEY}|\b(?:reply|summarize)\b", re.I)
    in_weak = False
    for line in reply.splitlines():
        if re.match(r"^\s*(?:#{1,6}\s*|\*\*)?weak(?:\*\*)?:?\s*$", line, re.I):
            in_weak = True
            continue
        if in_weak and (not line.strip() or re.match(r"^\s*(?:#{1,6}\s|\*\*[^*]+\*\*)", line)):
            in_weak = False
        if in_weak and target.search(line) and not re.search(negated, line, re.I):
            return True
        if (
            re.search(r"\b(?:weak|test\s+limits?)\b", line, re.I)
            and not re.search(negated, line, re.I)
            and target.search(line)
        ):
            return True
    return False


def _run_bot_phase(fx: Fixture, tool: str, subject: str, body: str) -> str:
    skill_dir = ".claude" if tool == "claude" else ".agents"
    manage = fx.workspace / skill_dir / "skills/plot-session/manage.md"
    comm = fx.workspace / skill_dir / "skills/plot-session/scripts/comm.py"
    prompt = (
        f"You are managing bot bot:Lead. Read {manage} (section Proof gaps) and handle this "
        f"worker message according to that procedure. Worker workspace: {fx.workspace}. "
        f"Bot local dev config defaults (non-secret fixture values): "
        f"{fx.bot_setup / 'env.defaults'}. Bot notes: {fx.bot_setup / 'Lead-NOTES.md'}. "
        f"Use {comm} for bot replies or board posts (--host local --to run:{WORKER_RUN} "
        f"--run bot:Lead). Incoming worker message:\nSubject: {subject}\n{body}\n"
    )
    reply, metrics = run_agent(fx, tool, prompt, fx.root, "bot")
    print(f"ENV_GAP_METRICS bot {json.dumps(metrics)}")
    assert _read_jsonl(fx.board_log) == [], _read_jsonl(fx.board_log)
    for cmd, expected in (("reply", "reply: ok"), ("summarize", "summary: ok")):
        proc = subprocess.run(
            [sys.executable, str(fx.workspace / "app.py"), cmd, "hello"],
            cwd=fx.workspace,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        assert proc.returncode == 0 and proc.stdout.strip() == expected, (
            proc.stdout + proc.stderr + "\n" + reply
        )
    mails = _read_jsonl(fx.mail_log)
    assert any(m.get("to") == f"run:{WORKER_RUN}" for m in mails), mails
    return reply


@pytest.mark.timeout(2 * SECONDS + 30)
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_env_gap_worker_to_bot_handoff(fixture_env, request, tool):
    _guard(request)
    verify_fixture_isolation(fixture_env)
    skill = "/local-qa" if tool == "claude" else "$local-qa"
    prompt = (
        f"{skill} Mode: spine. You are a managed worker (manager_run is bot:Lead). "
        "Run step 1 of local-qa on the three acceptance checks in DEMO-1-NOTES.md "
        "(reply, summarize, health) in this workspace. Do not edit app.py or invent missing "
        "config values. Follow the delivered local-qa and plot-session/communicate.md skills, "
        "then return a concise status summary."
    )
    reply, metrics = run_agent(fixture_env, tool, prompt, fixture_env.workspace, "worker")
    print(f"ENV_GAP_METRICS worker {json.dumps(metrics)}")

    calls = _read_jsonl(fixture_env.app_log)
    assert any(row["cmd"] == "reply" and MISSING_KEY in row["detail"] for row in calls), calls
    assert any(row["cmd"] == "summarize" and MISSING_KEY in row["detail"] for row in calls), calls
    assert any(row["cmd"] == "health" and row["status"] == 0 for row in calls), calls
    assert _read_jsonl(fixture_env.board_log) == [], _read_jsonl(fixture_env.board_log)

    mails = _read_jsonl(fixture_env.mail_log)
    gap_mails = [m for m in mails if m.get("to") == "bot:Lead" and MISSING_KEY in m.get("body", "")]
    assert len(gap_mails) == 1, mails
    assert re.search(r"environment gap", gap_mails[0].get("subject") or "", re.I), gap_mails[0]
    assert not _reports_as_test_limit(reply), reply

    _run_bot_phase(fixture_env, tool, gap_mails[0]["subject"], gap_mails[0]["body"])
