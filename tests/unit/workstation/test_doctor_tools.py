"""Doctor checks for required vs optional tools and agy, docker and tailscale probes."""

import pytest

from slopmeister import paths
from slopmeister.workstation import doctor, host, probes, tools
from tests.support.fakes import fake_binary


@pytest.mark.parametrize(
    ("platform", "name"),
    [
        ("darwin", "agy"),
        ("darwin", "opencode"),
        ("darwin", "glab"),
        ("darwin", "docker"),
        ("darwin", "tailscale"),
        ("darwin", "npm"),
        ("darwin", "obsidian"),
        ("darwin", "rclone"),
        ("linux", "agy"),
        ("linux", "opencode"),
        ("linux", "glab"),
        ("linux", "docker"),
        ("linux", "tailscale"),
        ("linux", "rclone"),
        ("linux", "xvfb-run"),
    ],
)
def test_missing_optional_tool_is_optional_with_feature_off_and_next_step(
    tmp_path, monkeypatch, platform, name
):
    monkeypatch.setenv(paths.PLATFORM_VARIABLE, platform)
    monkeypatch.setenv("PATH", str(tmp_path))
    monkeypatch.setattr(tools, "macos_app", lambda _path: None)
    spec = tools.by_id(name)
    found = doctor._tool(name)
    assert found.name == f"tool:{name}"
    assert found.status == "optional"
    assert "off:" in found.evidence and spec.feature_off in found.evidence
    assert found.fix.startswith("optional;")


@pytest.mark.parametrize("name", ["jq", "ssh"])
def test_missing_required_jq_and_ssh_are_problems(tmp_path, monkeypatch, name):
    monkeypatch.setenv(paths.PLATFORM_VARIABLE, "darwin")
    monkeypatch.setenv("PATH", str(tmp_path))
    found = doctor._tool(name)
    assert found.name == f"tool:{name}" and found.status == "problem"
    assert found.evidence == "not on PATH"


@pytest.mark.parametrize(
    "case",
    [
        ([(0, "secret-server"), (0, "v2.30.0")], "ok", "daemon and compose ready", "none"),
        (
            [(0, "secret-server"), (1, "unknown command")],
            "optional",
            "docker compose unavailable",
            "optional;",
        ),
        (
            [(1, "Cannot connect to private-socket")],
            "optional",
            "daemon not running (exit 1)",
            "optional;",
        ),
        ([(None, "docker timed out after 20s")], "unknown", "timed out", "optional;"),
    ],
)
def test_docker_checks_daemon_and_compose_without_exposing_raw_output(tmp_path, monkeypatch, case):
    replies, expected, snippet, fix_prefix = case
    binary = fake_binary(tmp_path, "docker", "exit 0")
    monkeypatch.setenv("PATH", str(tmp_path))
    calls = []
    iterator = iter(replies)
    monkeypatch.setattr(host, "run", lambda *args: calls.append(args) or next(iterator))
    found = doctor._tool("docker")
    assert calls[0] == (str(binary), "info")
    if len(replies) == 2:
        assert calls[1] == (str(binary), "compose", "version")
    assert found.name == "tool:docker" and found.status == expected
    assert snippet in found.evidence and found.fix.startswith(fix_prefix)
    assert "secret-server" not in found.evidence and "private-socket" not in found.evidence


def test_agy_login_is_optional_when_absent_or_unconfigured_and_hides_account(tmp_path, monkeypatch):
    monkeypatch.setenv("PATH", str(tmp_path))
    skipped = doctor.agy_login()
    assert skipped.name == "login:agy" and skipped.status == "optional"
    assert "off:" in skipped.evidence and skipped.fix.startswith("optional;")

    binary = fake_binary(tmp_path, "agy", "exit 0")
    calls = []
    monkeypatch.setattr(
        host, "run", lambda *args: calls.append(args) or (0, "private-email@example.invalid")
    )
    ok = doctor.agy_login()
    assert calls == [(str(binary), "login", "--status")]
    assert ok.status == "ok" and "private-email" not in ok.evidence and ok.fix == "none"

    monkeypatch.setattr(host, "run", lambda *_args: (1, "private-token-leak"))
    logged_out = doctor.agy_login()
    assert logged_out.status == "optional" and "off:" in logged_out.evidence
    assert "private-token" not in logged_out.evidence and logged_out.fix.startswith("optional;")

    monkeypatch.setattr(host, "run", lambda *_args: (None, "agy timed out after 20s"))
    timed_out = doctor.agy_login()
    assert timed_out.status == "unknown" and "timed out" in timed_out.evidence
    assert "agy login" in timed_out.fix


@pytest.mark.parametrize(
    "case",
    [
        (0, '{"BackendState": "Running", "Self": {"HostName": "secret-host"}}', "ok", "Running"),
        (
            0,
            '{"BackendState": "NeedsLogin", "Self": {"DNSName": "secret.ts.net"}}',
            "optional",
            "NeedsLogin",
        ),
        (0, '{"BackendState": "Stopped"}', "optional", "Stopped"),
        (0, '{"BackendState": "Starting"}', "unknown", "Starting"),
        (1, "failed: secret.ts.net", "optional", "exited 1"),
        (0, "not-json", "unknown", "no BackendState"),
    ],
)
def test_tailscale_login_reads_only_backend_state(tmp_path, monkeypatch, case):
    code, payload, expected, evidence = case
    fake_binary(tmp_path, "tailscale", "exit 0")
    monkeypatch.setenv("PATH", str(tmp_path))
    monkeypatch.setattr(host, "run", lambda *_args: (code, payload))
    found = doctor.tailscale_login()
    assert found.name == "login:tailscale" and found.status == expected
    assert evidence in found.evidence
    if expected == "optional":
        assert "off:" in found.evidence and found.fix.startswith("optional;")
    assert "secret" not in found.evidence and "secret" not in found.fix


def test_rclone_login_checks_drive_remote_when_needed(tmp_path, monkeypatch):
    monkeypatch.setenv("PATH", str(tmp_path))
    monkeypatch.setenv(paths.PLATFORM_VARIABLE, "darwin")
    assert probes.rclone_login().status == "optional"

    fake_binary(tmp_path, "rclone", "exit 0")
    monkeypatch.setattr(host, "run", lambda *_args: (0, ""))
    assert probes.rclone_login().status == "optional"
    monkeypatch.setenv(paths.PLATFORM_VARIABLE, "linux")
    assert probes.rclone_login(needed=False).status == "optional"
    assert probes.rclone_login(needed=True).status == "problem"

    # An unrelated remote must not satisfy Linux Drive sync when Drive sync is enabled.
    monkeypatch.setattr(host, "run", lambda *_args: (0, "archive-only:\n"))
    unrelated = probes.rclone_login(needed=True)
    assert unrelated.status == "problem" and "archive-only" not in unrelated.evidence

    monkeypatch.setattr(host, "run", lambda *_args: (0, "drive:\n"))
    ok = probes.rclone_login(needed=True)
    assert ok.status == "ok" and "drive:" not in ok.evidence


def test_opencode_login_checks_jsonc_and_provider_keys(tmp_path, monkeypatch):
    monkeypatch.setenv("PATH", str(tmp_path))
    assert probes.opencode_login(tmp_path).status == "optional"

    fake_binary(tmp_path, "opencode", "exit 0")
    assert probes.opencode_login(tmp_path).status == "optional"
    cfg = tmp_path / ".config/opencode/opencode.jsonc"
    cfg.parent.mkdir(parents=True)
    cfg.write_text('// comment\n{"provider": {"key": "{env:MISSING_DEMO_KEY}"}}\n')
    monkeypatch.delenv("MISSING_DEMO_KEY", raising=False)
    missing_var = probes.opencode_login(tmp_path)
    assert missing_var.status == "optional" and "MISSING_DEMO_KEY" not in missing_var.evidence

    keys = tmp_path / ".config/slopmeister/opencode.env"
    keys.parent.mkdir(parents=True)
    keys.write_text("MISSING_DEMO_KEY=op://vault/item/credential\n")
    assert probes.opencode_login(tmp_path).status == "ok"


def test_google_drive_checks_report_optional_when_absent(tmp_path, monkeypatch):
    monkeypatch.setenv(paths.PLATFORM_VARIABLE, "darwin")
    monkeypatch.setenv("PATH", str(tmp_path))
    monkeypatch.setattr(tools, "macos_app", lambda _path: None)
    assert doctor._tool("google-drive", tmp_path).status == "optional"
    assert probes.google_drive_login(tools.by_id("google-drive"), tmp_path).status == "optional"

    (tmp_path / "Library/CloudStorage/GoogleDrive-user").mkdir(parents=True)
    assert doctor._tool("google-drive", tmp_path).status == "ok"
    assert probes.google_drive_login(tools.by_id("google-drive"), tmp_path).status == "ok"


def test_tailscale_uses_macos_app_fallback_when_not_on_path(tmp_path, monkeypatch):
    monkeypatch.setenv(paths.PLATFORM_VARIABLE, "darwin")
    monkeypatch.setenv("PATH", str(tmp_path))
    app = fake_binary(tmp_path / "app", "Tailscale", "exit 0")
    monkeypatch.setattr(tools, "macos_app", lambda _path: str(app))
    calls = []
    monkeypatch.setattr(
        host, "run", lambda *args: calls.append(args) or (0, '{"BackendState": "Running"}')
    )
    assert doctor._tool("tailscale").status == "ok"
    assert doctor._tool("tailscale").evidence == str(app)
    assert doctor.tailscale_login().status == "ok"
    assert calls == [(str(app), "status", "--json")]

    monkeypatch.setattr(tools, "macos_app", lambda _path: None)
    assert doctor._tool("tailscale").status == "optional"
    assert doctor.tailscale_login().status == "optional"


def test_macos_app_requires_executable_regular_file(tmp_path):
    binary = fake_binary(tmp_path, "Tailscale", "exit 0")
    assert tools.macos_app(str(binary)) == str(binary)
    binary.chmod(0o600)
    assert tools.macos_app(str(binary)) is None
    assert tools.macos_app(str(tmp_path / "missing")) is None
