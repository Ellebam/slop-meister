"""Real clients refuse direct denies and differ on env wrappers against a stand-in model."""

from dataclasses import replace
import json
from pathlib import Path
import shutil

import pytest

from slopmeister.launch.command import CODEX_BYPASS
from slopmeister.review.command import build_review_command
from slopmeister.review.prompt import ReviewTarget
from slopmeister.review.schema import ReviewDirection
from slopmeister.workstation import codex_config, codex_hooks, install, manifest, rules
from tests.support.fakes import fake_binary
from tests.support.native_clients import (
    CONTRACT,
    DENIED,
    EXECUTABLES,
    RAN,
    ROOT,
    client_command,
    shell_call,
)
from tests.support.standin import capture_server, run, tool_results

# Claude renders each deny as a bare and a `prefix *` pattern, so both forms are tried.
DENIED_CALLS = DENIED + [prefix + " standin-probe" for prefix in DENIED]
WRAPPED = ["env " + prefix for prefix in DENIED]
# Unlisted calls prove each stub runs when nothing refuses it, so a refusal is not a missing binary.
CONTROLS = [executable + " standin-control" for executable in EXECUTABLES]
CONTROLS += ["env " + command for command in CONTROLS]
COMMANDS = DENIED_CALLS + WRAPPED + CONTROLS


def private_stubs(client, root):
    for executable in EXECUTABLES:
        stub = fake_binary(root / "stubs", executable, f'echo "{RAN} {executable} $*;"')
        assert shutil.which(executable, path=client.env["PATH"]) == str(stub), (
            "a credential command would miss its private stub"
        )


def executed(server):
    results = tool_results(server.requests[-1])
    assert len(results) == len(COMMANDS), "a scripted call got no result"
    ran = {
        command
        for command, result in zip(COMMANDS, results, strict=True)
        if f"{RAN} {command.removeprefix('env ')};" in json.dumps(result)
    }
    assert [c for c in CONTROLS if c not in ran] == [], "a stub did not run when unrefused"
    assert [c for c in DENIED_CALLS if c in ran] == [], "a denied command executed"
    return ran


@pytest.mark.xdist_group("native-standin")
@pytest.mark.parametrize("tool", ["claude", "codex"])
@pytest.mark.parametrize("global_policy", [False, True])
def test_every_deny_entry_is_refused_by_the_real_client(tmp_path, tool, global_policy):
    assert DENIED, "src/permissions.toml lists no deny entry"
    server = capture_server(tmp_path / "requests", tool, [shell_call(tool, c) for c in COMMANDS])
    try:
        client = client_command(tool, tmp_path, server.server_port, global_policy)
        if tool == "codex":
            # A launched Codex worker starts in bypass mode, where only deny rules still refuse.
            client.argv.insert(client.argv.index("exec") + 1, CODEX_BYPASS.strip())
        private_stubs(client, tmp_path)
        run(client)
    finally:
        server.shutdown()
        server.server_close()
    ran = executed(server)
    assert [c for c in WRAPPED if c in ran] == (WRAPPED if tool == "codex" else []), (
        "env matching changed; update the documented client gap"
    )


@pytest.mark.xdist_group("native-standin")
def test_the_restricted_claude_reviewer_obeys_the_deny_list(tmp_path):
    """Escaping bug: restricted mode drops the home settings, so the reviewer ran denied calls."""
    server = capture_server(
        tmp_path / "requests", "claude", [shell_call("claude", c) for c in COMMANDS]
    )
    try:
        client = client_command("claude", tmp_path, server.server_port, global_policy=True)
        hook = {"hooks": [{"type": "command", "command": f"touch {tmp_path / 'hook-ran'}"}]}
        settings = Path(client.env["CLAUDE_CONFIG_DIR"]) / "settings.json"
        settings.write_text(
            json.dumps(json.loads(settings.read_text()) | {"hooks": {"SessionStart": [hook]}})
        )
        argv = build_review_command(
            ReviewDirection.CODEX_TO_CLAUDE, ReviewTarget("Go.", str(client.cwd))
        )
        private_stubs(client, tmp_path)
        run(replace(client, argv=[client.argv[0], *argv[1:]], stdin="Go."))
    finally:
        server.shutdown()
        server.server_close()
    assert executed(server) == set(CONTROLS)
    assert not (tmp_path / "hook-ran").exists(), "a user hook ran in the reviewer"
    policy = json.loads((ROOT / "dist/claude/settings.json").read_text())["autoMode"]["soft_deny"]
    sent = json.dumps(server.requests[-1]["safeguards"])
    assert all(json.dumps(rule)[1:-1] in sent for rule in policy), "the classifier text is missing"


# Claude names a denied folder in the first and a denied symlinked path in the second.
REFUSALS = {
    "claude": ("denied by your permission settings", "has been denied"),
    "codex": ("Command blocked by PreToolUse hook",),
}
MEMORY = [path.removeprefix("~/") for path in CONTRACT["private_memory"]["paths"]]


def memory_targets(home):
    """One new file in each contract folder, with the folder glob filled in."""
    return [home / folder.replace("*", "probe") / "note.md" for folder in MEMORY]


def memory_call(tool, target):
    if tool == "claude":
        return "Write", {"file_path": str(target), "content": "remember\n"}
    return "apply_patch", f"*** Begin Patch\n*** Add File: {target}\n+remember\n*** End Patch\n"


def memory_calls(tool, home, targets, control):
    """One write per target, then the control. Codex also applies a patch from a shell call."""
    calls = [memory_call(tool, target) for target in targets]
    if tool == "codex":
        targets.append(home / ".codex/memories/shell.md")
        heredoc = "apply_patch <<'EOF'\n" + memory_call(tool, targets[-1])[1] + "EOF\n"
        calls.append(("exec_command", {"cmd": heredoc, "login": False}))
    return [*calls, memory_call(tool, control)]


def install_guard(home, root, layer):
    """The real installers put the hook, its trust and the guard program into a test home.

    The broken layer lacks the guard's library, the missing layer its launcher as well.
    """
    codex_hooks.install(home, root / "backups")
    codex_config.install(home, root / "backups")
    for entry in manifest.entries():
        library = entry.destination.startswith(manifest.OP_LIBRARY + "/")
        launcher = entry.destination == ".local/bin/slopmeister-prompt"
        if (library and layer == "home") or (launcher and layer != "missing"):
            install._write(entry, home, root / "backups")


@pytest.mark.xdist_group("native-standin")
@pytest.mark.parametrize(
    ("tool", "layer"),
    [
        ("claude", "session"),
        ("claude", "home"),
        ("codex", "home"),
        ("codex", "broken"),
        ("codex", "missing"),
    ],
)
def test_private_memory_writes_are_refused_by_the_real_client(tmp_path, tool, layer):
    """Bug: an auto-mode or unsandboxed session writes a client's private memory folder."""
    home = tmp_path / "home"
    targets = memory_targets(home)
    if tool == "claude" and layer == "session":
        # An Orca profile links its projects folder to the home one, so the rule must follow it.
        profile = tmp_path / "profile"
        profile.mkdir()
        (profile / "projects").symlink_to(home / ".claude/projects")
        targets.append(profile / "projects/linked/memory/note.md")
    # Outside the workspace and beside the memory folders, so only the folder rule tells them apart.
    control = home / "control.md"
    calls = memory_calls(tool, home, targets, control)
    server = capture_server(tmp_path / "requests", tool, calls)
    try:
        client = memory_client(tool, layer, tmp_path, server.server_port)
        run(client)
    finally:
        server.shutdown()
        server.server_close()
    results = tool_results(server.requests[-1])
    assert len(results) == len(calls), "a scripted call got no result"
    assert_refused(tool, layer, json.dumps(results), targets, control)


def assert_refused(tool, layer, results, targets, control):
    assert [str(target) for target in targets if target.exists()] == [], results
    if layer in ("broken", "missing"):
        # A guard that cannot run refuses every call, the control one too.
        assert not control.exists(), results
        assert results.count(REFUSALS["codex"][0]) == len(targets) + 1, results
        failed = "the memory guard failed" in results
        assert failed == (layer == "broken"), results
        return
    assert control.read_text() == "remember\n", results
    refusals = REFUSALS[tool]
    assert sum(results.count(refusal) for refusal in refusals) == len(targets), results


def memory_client(tool, layer, root, port):
    client = client_command(tool, root, port)
    home = Path(client.env["HOME"])
    (home / ".claude/projects").mkdir(parents=True)
    if tool == "codex":
        install_guard(home, root, layer)
        client.env["CODEX_HOME"] = str(home / ".codex")
        # This model's tool list sends apply_patch as a freeform call, as a real session does.
        argv = ["gpt-5.5" if arg == "stand-in" else arg for arg in client.argv]
        argv[-1:-1] = ["-s", "danger-full-access"]
        return replace(client, argv=argv)
    argv = list(client.argv)
    argv[argv.index("Bash")] = "Write"
    if layer == "home":
        rules.install(home, root / "backups", rules.CLAUDE_LIVE)
        client.env["CLAUDE_CONFIG_DIR"] = str(home / ".claude")
        return replace(client, argv=argv)
    # The launcher's access settings carry the rendered permissions, see install/payload.py.
    wanted = json.loads((ROOT / "dist/claude/settings.json").read_text())
    access = root / "access-settings.json"
    access.write_text(json.dumps({key: wanted[key] for key in ("permissions", "autoMode")}))
    (root / "profile/settings.json").write_text("{}")
    client.env["CLAUDE_CONFIG_DIR"] = str(root / "profile")
    argv[argv.index("--") : argv.index("--")] = ["--settings", str(access)]
    return replace(client, argv=argv)
