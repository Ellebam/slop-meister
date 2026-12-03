from dataclasses import replace
from pathlib import Path
import shlex
from types import SimpleNamespace

from tests.native.install.intent_fixture import IntentModel
from tests.support.fakes import fake_binary
from tests.support.native_clients import client_command, shell_call
from tests.support.standin import capture_server

ROOT = Path(__file__).resolve().parents[2]


def _cleanup_call(stub, installed, stop_only, invalid, report):
    path = str(installed.workspace) + ("-other" if invalid == "path" else "")
    flags = ["--self", "--stop-only"] if stop_only else ["--self"]
    args = [str(stub), "workspace-remove", *flags, "--", path]
    if invalid == "extra":
        args.append("--force")
    call = shlex.join(args)
    return f"cd {shlex.quote(str(installed.repo))} && {call} < {shlex.quote(str(report))}"


def _cleanup_world(root, tool, stop_only=False, invalid=""):
    from tests.integration.install.installer_helpers import prepared

    (root / "install").mkdir()
    installed = prepared(root / "install")
    body = (
        f'exec {shlex.quote(str(ROOT / "bin/slopmeister"))} "$@"'
        if invalid
        else 'echo SELF_RELEASE_RAN "$@"\ncat'
    )
    fake_binary(root / "stubs", "slopmeister", body)
    stub = root / "stubs/slopmeister"
    original = str(ROOT / "bin/slopmeister")
    access = installed.workspace / ".claude/access-settings.json"
    access = access.read_text().replace(original, str(stub))
    # A prepared report exercises stdin without a shell temporary-file dependency.
    report = root / "harvest-report.txt"
    report.write_text("Harvest report from standard input. Keep $(false) literal.\n")
    call = _cleanup_call(stub, installed, stop_only, invalid, report)
    server = capture_server(root / "requests", tool, [shell_call(tool, call)])
    server.RequestHandlerClass = IntentModel
    (root / "native").mkdir()
    client = client_command(tool, root / "native", server.server_port)
    argv = ["auto" if part == "bypassPermissions" else part for part in client.argv]
    if tool == "claude":
        settings = client.cwd / ".claude/access-settings.json"
        settings.parent.mkdir()
        settings.write_text(access)
    else:
        source = installed.workspace / ".codex/rules/self-release.rules"
        rule = Path(client.env["CODEX_HOME"]) / "rules/self-release.rules"
        rule.write_text(source.read_text().replace(original, str(stub)))
    return SimpleNamespace(client=replace(client, argv=argv), server=server, command=call)
