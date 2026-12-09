"""Small vault-runtime units that do not need a subprocess or repository."""

import json
import os
from pathlib import Path

import pytest

from slopmeister.vault.runtime import lint, obsidian, repository


def test_named_commit_does_not_change_its_callers_environment(tmp_path, monkeypatch, capsys):
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("VAULTGIT", str(tmp_path / "caller-wrapper"))
    before = dict(os.environ)
    try:
        assert repository.commit_cli(["Record note", "--", "note.md"]) == 1
        assert "no vaultgit wrapper" in capsys.readouterr().err
        assert dict(os.environ) == before
    finally:
        os.environ.clear()
        os.environ.update(before)


def test_heading_matches_text_slug_and_percent_encoding(tmp_path: Path) -> None:
    note = tmp_path / "note.md"
    note.write_text("# Top\n\n## Punctuation: A/B?\n")
    assert lint.heading_exists(note, "Punctuation: A/B?")
    assert lint.heading_exists(note, "punctuation-ab")
    assert lint.heading_exists(note, "Punctuation%3A%20A%2FB%3F")
    assert not lint.heading_exists(note, "Missing")


def test_missing_obsidian_binary_is_an_optional_adapter_failure(monkeypatch) -> None:
    def missing(*args, **kwargs):
        raise FileNotFoundError

    monkeypatch.setattr(obsidian.subprocess, "Popen", missing)
    assert obsidian.call(["vault=obsidian", "search", "query=term"])[0] == 127


def test_note_bytes_refuses_a_dataless_note_and_names_the_drive_mirror(
    tmp_path: Path, monkeypatch
) -> None:
    """A dataless placeholder cannot be read as an empty note."""
    (tmp_path / "note.md").write_bytes(b"")
    monkeypatch.setattr(repository, "_dataless", lambda path: True)
    with pytest.raises(OSError, match="Drive mirror.*find .* -flags \\+dataless"):
        repository.note_bytes("note.md", tmp_path)


def test_note_bytes_refuses_symlink_and_parent_escape(tmp_path: Path) -> None:
    vault = tmp_path / "vault"
    vault.mkdir()
    outside = tmp_path / "outside.md"
    outside.write_text("private\n")
    (vault / "linked.md").symlink_to(outside)
    with pytest.raises(OSError, match="symlink"):
        repository.note_bytes("linked.md", vault)
    with pytest.raises(OSError, match="vault-relative"):
        repository.note_bytes("../outside.md", vault)


def test_only_well_formed_listings_of_other_hosts_count(tmp_path: Path) -> None:
    """A synced listing is untrusted input. A bad one must read as no proof, never crash adopt."""
    good = {"alias": "agent-host", "committed": 1.0, "blobs": {"a.md": "0" * 40}}
    files = {
        "agent-host": json.dumps(good),
        "laptop": json.dumps(good | {"alias": "laptop"}),
        "broken": "{",
        "renamed": json.dumps(good),
        "list": "[]",
        "untimed": json.dumps(good | {"alias": "untimed", "committed": "soon"}),
        "endless": json.dumps(good | {"alias": "endless"}).replace("1.0", "1e999"),
    }
    for alias, text in files.items():
        (tmp_path / f"vault-head-{alias}.json").write_text(text)
    assert repository._listings(tmp_path, "laptop") == [good]
