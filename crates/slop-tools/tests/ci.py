"""Drive the Python and Rust commands against the same recorded provider responses."""

import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from tests.support.ci_rerun import change, invoke, world


def confirm(root, repo):
    launch = root / ".local/state/slop/launch"
    launch.mkdir(parents=True, exist_ok=True)
    record = launch / (hashlib.sha256(bytes(repo)).hexdigest() + ".json")
    record.write_text(
        json.dumps(
            dict(
                version=1,
                state="confirmed",
                workspace=str(repo),
                task=repo.name,
                tool="opencode",
                session_id="test",
            )
        )
    )
    record.chmod(0o600)


def compare(provider, fixture, changes, options):
    repo, env, state = fixture
    root = state.parent
    calls = root / "calls.jsonl"
    calls.write_text("")
    change(fixture, **changes)
    initial = state.read_bytes()
    expected, writes = invoke(fixture, *options)
    state.write_bytes(initial)
    calls.write_text("")
    confirm(root, repo)
    env = dict(env, HOME=str(root), SLOPMEISTER_SESSION_WORKSPACE=str(repo))
    cmd = [sys.argv[1], "ci", "rerun", "--run", "7", *options]
    out = subprocess.run(cmd, cwd=repo, env=env, capture_output=True, text=True, timeout=15)
    actual = [json.loads(line) for line in calls.read_text().splitlines()]
    mutations = [call for call in actual if "POST" in call or "PATCH" in call]
    assert out.returncode == expected.returncode, (provider, changes, expected.stderr, out.stderr)

    def normalized(commands):
        return [
            args[: args.index("--in-file")] if "--in-file" in args else args for args in commands
        ]

    assert normalized(mutations) == normalized(writes), (
        provider,
        changes,
        mutations,
        writes,
        out.stderr,
    )
    assert "sensitive-provider-diagnostic" not in out.stderr + out.stdout
    assert [json.loads(line) for line in out.stdout.splitlines()] == [
        json.loads(line) for line in expected.stdout.splitlines()
    ], (provider, changes, expected.stdout, out.stdout)
    if not changes:
        assert len(writes) == 1 and not out.returncode
        calls.write_text("")
        bad = subprocess.run(
            cmd + ["--cwd", str(root)], cwd=repo, env=env, capture_output=True, text=True
        )
        assert (
            bad.returncode == 1 and "outside this session" in bad.stderr and not calls.read_text()
        )


for service in ["github", "gitlab", "azure"]:
    with tempfile.TemporaryDirectory() as folder:
        fixture = world(Path(folder).resolve(), service)
        original = fixture[2].read_bytes()
        for update, flags in [
            ({}, []),
            ({"attempt": 2}, []),
            ({"repository_id": 42}, []),
            ({"uncertain": True}, []),
            ({"attempt": 2}, ["--status"]),
            ({"branch": "main", "merged": True, "head_sha": "b" * 40}, []),
        ]:
            fixture[2].write_bytes(original)
            compare(service, fixture, update, flags)
