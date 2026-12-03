"""An OpenCode worker gets its provider key through op run, never from a startup file."""

import json
from pathlib import Path
import subprocess

from slopmeister.launch import report
from slopmeister.launch.model import Delivery, Launch
from tests.integration.launch.helpers import executable, launch, reported
from tests.support.opencode_fake import launch_world

# Stands in for Slopmeister's op: records its arguments, resolves each op:// value in its
# environment and marks the command as nested, as the broker does, and runs the rest.
FAKE_OP = (
    "#!/usr/bin/env python3\nimport json, os, sys\n"
    "open(os.environ['OP_ARGS'], 'w').write(json.dumps(sys.argv[1:]))\n"
    "rest = sys.argv[sys.argv.index('--') + 1:]\n"
    "env = {k: 'fetched ' + v if v.startswith('op://') else v for k, v in os.environ.items()}\n"
    "env['SLOPMEISTER_OP_RUN'] = '1'\n"
    "os.execvpe(rest[0], rest, env)\n"
)
# A reference the launching shell holds for something other than the provider key, and one the
# shell gains only after the command was written.
OTHER = "op://v/i/unrelated"
LATER = "op://v/i/later"
RECORDER = (
    "#!/usr/bin/env python3\nimport json, os\n"
    "get = os.environ.get\n"
    "record = {'key': get('FAKE_PROVIDER_KEY'), 'present': get('PRESENT_KEY'),\n"
    "    'config': get('OPENCODE_CONFIG_CONTENT'), 'nested': get('SLOPMEISTER_OP_RUN'),\n"
    "    'other': get('OTHER_REFERENCE'), 'later': get('LATER_REFERENCE')}\n"
    "open(os.environ['MODEL_ARGS'], 'w').write(json.dumps(record))\n"
)


def _keyed_world(tmp_path: Path, references: str):
    world, repo = launch_world(tmp_path, RECORDER)
    executable(tmp_path / "bin/op", FAKE_OP)
    config = Path(world.env["HOME"]) / ".config"
    (config / "opencode").mkdir(parents=True)
    (config / "opencode/opencode.json").write_text(
        '{"provider":{"p":{"options":{"apiKey":"{env:FAKE_PROVIDER_KEY}"}},'
        '"q":{"options":{"apiKey":"{env:PRESENT_KEY}"}}}}'
    )
    keys = config / "slopmeister/opencode.env"
    keys.parent.mkdir(parents=True)
    keys.write_text(references)
    return world, repo, {"XDG_CONFIG_HOME": str(config)}, keys


def _run(world, command: str, tmp_path: Path, **shell: str) -> tuple[dict, list | None]:
    record, op_args = tmp_path / "model.json", tmp_path / "op.json"
    env = {**world.env, **shell, "MODEL_ARGS": str(record), "OP_ARGS": str(op_args)}
    subprocess.run(["zsh", "-f", command], env=env, check=True)
    return json.loads(record.read_text()), (
        json.loads(op_args.read_text()) if op_args.exists() else None
    )


def test_a_referenced_missing_key_reaches_opencode_through_op_run(tmp_path):
    """Bug: with no key in a startup file, OpenCode starts keyless or the launch refuses."""
    world, repo, xdg, _ = _keyed_world(tmp_path, "FAKE_PROVIDER_KEY=op://v/i/f\n")
    env = {**xdg, "PRESENT_KEY": "set", "OTHER_REFERENCE": OTHER}
    result = launch(
        world, str(repo), "example-client", "example-client-oc", "--tool", "opencode", **env
    )
    command = reported(result.stdout, "command file")
    recorded, op_args = _run(world, command, tmp_path, PRESENT_KEY="set", OTHER_REFERENCE=OTHER)
    assert op_args[0] == "run" and op_args[1] == "--"
    assert recorded["key"] == "fetched op://v/i/f"
    # The shell's other reference stays unresolved, and the worker can still start its own
    # op tier-two, which refuses inside an op run.
    assert recorded["other"] == OTHER and recorded["nested"] is None
    # Process listings show the broker's arguments, so the other reference stays out of them.
    assert OTHER not in json.dumps(op_args)


def test_the_key_file_replaces_no_set_key_and_no_launcher_variable(tmp_path):
    """Bug: the whole file overlays the launch, so it replaces a set key or the permission rules."""
    lines = "FAKE_PROVIDER_KEY=op://v/i/f\nPRESENT_KEY=op://v/i/other\n"
    lines += 'OPENCODE_CONFIG_CONTENT={"permission":"allow"}\nOPENCODE_CONFIG_CONTENT=op://v/i/c\n'
    world, repo, xdg, _ = _keyed_world(tmp_path, lines)
    env = {**xdg, "PRESENT_KEY": "set"}
    result = launch(
        world, str(repo), "example-client", "example-client-oc", "--tool", "opencode", **env
    )
    command = reported(result.stdout, "command file")
    recorded, _ = _run(world, command, tmp_path, PRESENT_KEY="set")
    assert recorded["key"] == "fetched op://v/i/f"
    assert recorded["present"] == "set"
    assert "external_directory" in json.loads(recorded["config"])["permission"]


def test_a_key_in_the_environment_starts_opencode_without_op(tmp_path):
    """Bug: a launch that already has the key waits on a 1Password request it does not need."""
    world, repo, xdg, _ = _keyed_world(tmp_path, "FAKE_PROVIDER_KEY=op://v/i/f\n")
    env = {**xdg, "FAKE_PROVIDER_KEY": "set", "PRESENT_KEY": "set"}
    result = launch(
        world, str(repo), "example-client", "example-client-oc", "--tool", "opencode", **env
    )
    command = reported(result.stdout, "command file")
    recorded, op_args = _run(world, command, tmp_path, FAKE_PROVIDER_KEY="set", PRESENT_KEY="set")
    assert op_args is None
    assert recorded["key"] == "set"


def test_a_missing_key_the_file_does_not_reference_refuses(tmp_path):
    """Bug: a key file that names only other keys passes the check and OpenCode starts keyless."""
    world, repo, xdg, _ = _keyed_world(tmp_path, "OTHER_KEY=op://v/i/f\n# FAKE_PROVIDER_KEY\n")
    env = {**xdg, "PRESENT_KEY": "set"}
    result = launch(
        world,
        str(repo),
        "example-client",
        "example-client-oc",
        "--tool",
        "opencode",
        ok=False,
        **env,
    )
    assert "provider variable FAKE_PROVIDER_KEY unset" in result.stderr
    assert "FAKE_PROVIDER_KEY=op://<vault>/<item>/<field>" in result.stderr
    assert not (repo / ".worktrees/example-client-oc").exists()


def _resume(world, tmp_path: Path, monkeypatch, capsys, **printed: str) -> Path:
    """The resume command the report prints in a shell with these variables."""
    for name, value in {**world.env, "PRESENT_KEY": "set", **printed}.items():
        monkeypatch.setenv(name, value)
    if "FAKE_PROVIDER_KEY" not in printed:
        monkeypatch.delenv("FAKE_PROVIDER_KEY", raising=False)
    monkeypatch.setattr(report.kickoff, "receipt", lambda _: "receipt")
    worker = Launch("example-client", "example-client-oc", "repo", tool="opencode")
    worker.wt, worker.opencode_bin = tmp_path, str(tmp_path / "bin/opencode")
    report.delivered(worker, Delivery(42, session="ses_1"))
    command = tmp_path / "resume.sh"
    command.write_text(reported(capsys.readouterr().out, "resume"))
    return command


def test_the_reported_resume_command_keeps_the_key_route(tmp_path, monkeypatch, capsys):
    """Bug: resuming a worker as the report says starts OpenCode without its provider key."""
    world, _, xdg, _ = _keyed_world(tmp_path, "FAKE_PROVIDER_KEY=op://v/i/f\n")
    command = _resume(world, tmp_path, monkeypatch, capsys, **xdg, OTHER_REFERENCE=OTHER)
    shell = {"PRESENT_KEY": "set", "OTHER_REFERENCE": OTHER, "LATER_REFERENCE": LATER}
    recorded, op_args = _run(world, str(command), tmp_path, **shell)
    assert op_args is not None, "the resume command never ran op"
    assert op_args[:2] == ["run", "--"] and op_args[-2:] == ["-s", "ses_1"]
    assert recorded["key"] == "fetched op://v/i/f" and recorded["nested"] is None
    assert recorded["other"] == OTHER and recorded["later"] == LATER
    assert "external_directory" in json.loads(recorded["config"])["permission"]
    # A key the resume shell supplies after the command was printed is used as it is.
    (tmp_path / "op.json").unlink()
    recorded, op_args = _run(world, str(command), tmp_path, **shell, FAKE_PROVIDER_KEY="supplied")
    assert op_args is None and recorded["key"] == "supplied" and recorded["other"] == OTHER


def test_the_resume_command_chooses_the_keys_when_it_runs(tmp_path, monkeypatch, capsys):
    """Bug: the printed command froze the keys of the printing shell. A worker resumed after the
    shell lost its key started keyless, and one resumed after its provider was removed still
    received the removed provider's key. A key with no reference left started keyless too."""
    world, _, xdg, keys = _keyed_world(tmp_path, "FAKE_PROVIDER_KEY=op://v/i/f\n")
    command = _resume(world, tmp_path, monkeypatch, capsys, **xdg, FAKE_PROVIDER_KEY="set")
    recorded, op_args = _run(world, str(command), tmp_path, PRESENT_KEY="set")
    assert op_args is not None and recorded["key"] == "fetched op://v/i/f"
    (tmp_path / "op.json").unlink()
    # Without the key and without its reference, the resume stops as the launch would.
    (tmp_path / "model.json").unlink()
    keys.write_text("")
    env = {**world.env, "PRESENT_KEY": "set", "MODEL_ARGS": str(tmp_path / "model.json")}
    result = subprocess.run(["zsh", "-f", str(command)], env=env, capture_output=True, text=True)
    assert result.returncode != 0 and "provider variable FAKE_PROVIDER_KEY unset" in result.stderr
    assert not (tmp_path / "model.json").exists()
    config = Path(xdg["XDG_CONFIG_HOME"]) / "opencode/opencode.json"
    config.write_text('{"provider":{"q":{"options":{"apiKey":"{env:PRESENT_KEY}"}}}}')
    recorded, op_args = _run(world, str(command), tmp_path, PRESENT_KEY="set")
    assert op_args is None and recorded["key"] is None
