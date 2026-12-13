"""Doctor session-permissions row reports effective state without exposing private text."""

import json

from slopmeister.workstation import codex_config, codex_hooks, prerequisites, rules


def test_session_permissions_reports_effective_state_without_leaking_rules(tmp_path, monkeypatch):
    """Bug: doctor hid effective Claude mode, classifier defaults and Codex hook trust."""
    missing = prerequisites.session_permissions(tmp_path)
    assert missing.name == "session-permissions" and missing.status == "unknown"

    claude = tmp_path / rules.CLAUDE_LIVE
    claude.parent.mkdir(parents=True)
    claude.write_text(
        json.dumps(
            {
                "permissions": {"deny": ["Bash(secret-rule:*)"]},
                "autoMode": {"soft_deny": ["$defaults", "private-classifier-line"]},
            }
        )
    )
    codex_rules = tmp_path / rules.CODEX_LIVE
    codex_rules.parent.mkdir(parents=True)
    codex_rules.write_text(
        '# prefix_rule(pattern=["ignored"], decision="forbidden")\n'
        'prefix_rule (pattern=["rm"], decision="forbidden")\n'
    )
    (tmp_path / codex_config.NAME).write_text("model_context_window = 872000\n")
    codex_hooks.install(tmp_path, tmp_path / "bak")

    monkeypatch.setattr(codex_config, "_trust", lambda live, home: "trusted")
    found = prerequisites.session_permissions(tmp_path)
    assert found.status == "ok"
    assert "claude: mode=default, denies=1, classifier=defaults-on (2 soft_deny)" in found.evidence
    assert "codex: 1 rules, hooks=trusted" in found.evidence
    assert "secret-rule" not in found.evidence and "private-classifier-line" not in found.evidence

    claude.write_text(json.dumps({"permissions": {"defaultMode": "bypassPermissions", "deny": []}}))
    monkeypatch.setattr(codex_config, "_trust", lambda live, home: "disabled")
    disabled = prerequisites.session_permissions(tmp_path)
    assert disabled.status == "problem" and "hooks=disabled" in disabled.evidence
    assert "classifier=off (bypass)" in disabled.evidence and "/hooks" in disabled.fix


def test_session_permissions_masks_unrecognized_mode_and_flags_malformed_or_symlinks(
    tmp_path, monkeypatch
):
    """Security: private defaultMode strings, malformed shapes and symlinks return unknown."""
    claude = tmp_path / rules.CLAUDE_LIVE
    claude.parent.mkdir(parents=True)
    codex_rules = tmp_path / rules.CODEX_LIVE
    codex_rules.parent.mkdir(parents=True)
    codex_rules.write_text('prefix_rule(pattern=["rm"], decision="forbidden")\n')
    (tmp_path / codex_config.NAME).write_text("model_context_window = 872000\n")
    codex_hooks.install(tmp_path, tmp_path / "bak")
    monkeypatch.setattr(codex_config, "_trust", lambda live, home: "trusted")

    claude.write_text(json.dumps({"permissions": {"defaultMode": "PRIVATE-MODE"}}))
    unrec = prerequisites.session_permissions(tmp_path)
    assert unrec.status == "unknown" and "PRIVATE-MODE" not in unrec.evidence + unrec.fix
    assert "mode=unrecognized" in unrec.evidence

    for bad, expected in (
        ({"permissions": "not-an-object"}, ("unknown", "claude: unreadable")),
        ({"permissions": {"deny": "not-a-list"}}, ("unknown", "claude: unreadable")),
        ({"autoMode": {"other": ["$defaults"]}}, ("ok", "defaults-off")),
    ):
        claude.write_text(json.dumps(bad))
        res = prerequisites.session_permissions(tmp_path)
        assert res.status == expected[0] and expected[1] in res.evidence

    target = tmp_path / "elsewhere.json"
    target.write_text("{}")
    claude.unlink()
    claude.symlink_to(target)
    linked = prerequisites.session_permissions(tmp_path)
    assert linked.status == "unknown" and "claude: unreadable" in linked.evidence


def test_session_permissions_detects_missing_empty_and_untrusted_codex_hooks(tmp_path):
    """Bug: doctor reported hooks=trusted when .codex/hooks.json was missing or empty."""
    claude = tmp_path / rules.CLAUDE_LIVE
    claude.parent.mkdir(parents=True)
    claude.write_text(json.dumps({"permissions": {"defaultMode": "default", "deny": []}}))
    codex_rules = tmp_path / rules.CODEX_LIVE
    codex_rules.parent.mkdir(parents=True)
    codex_rules.write_text('prefix_rule(pattern=["rm"], decision="forbidden")\n')
    codex_hooks.install(tmp_path, tmp_path / "bak")
    codex_config.install(tmp_path, tmp_path / "bak")

    ok = prerequisites.session_permissions(tmp_path)
    assert ok.status == "ok" and "hooks=trusted" in ok.evidence

    (tmp_path / codex_hooks.NAME).unlink()
    absent = prerequisites.session_permissions(tmp_path)
    assert absent.status == "unknown" and "hooks=missing" in absent.evidence

    (tmp_path / codex_hooks.NAME).write_text("{}\n")
    empty = prerequisites.session_permissions(tmp_path)
    assert empty.status == "problem" and "hooks=differs" in empty.evidence

    codex_hooks.install(tmp_path, tmp_path / "bak2")
    (tmp_path / codex_config.NAME).write_text("model_context_window = 872000\n")
    untrusted = prerequisites.session_permissions(tmp_path)
    assert untrusted.status == "problem" and "hooks=untrusted" in untrusted.evidence
