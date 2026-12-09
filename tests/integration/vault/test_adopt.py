"""A note committed on one host and synced as a file can be adopted by name on the other."""

import json
import os
from pathlib import Path
import shutil

import pytest

from tests.support.vault_repository import run, vault_host, vaultgit

NOTE = "note.md"


@pytest.fixture
def hosts(tmp_path: Path) -> tuple[dict[str, str], Path, dict[str, str], Path]:
    """agent-host has a real vault and mirrors My Drive. laptop links its vault into that Drive."""
    drive = tmp_path / "drive"
    (drive / "obsidian/_system").mkdir(parents=True)
    (drive / "obsidian/_system/start.md").write_text("# Fixture\n")
    (drive / "obsidian" / NOTE).write_text("first\n")
    laptop, laptop_vault = vault_host(tmp_path / "laptop", "laptop", drive / "obsidian")
    agent_root = tmp_path / "agent-host"
    agent, agent_vault = vault_host(agent_root, "agent-host")
    (agent_root / "home/My Drive").symlink_to(drive, target_is_directory=True)
    (agent_vault / NOTE).write_text("first\n")
    assert run("commit", "Add", "note", "--", NOTE, env=agent).returncode == 0
    return agent, agent_vault, laptop, laptop_vault


def sync(source: Path, target: Path) -> None:
    """Drive carries the bytes and the modification time, never the commit."""
    shutil.copy2(source / NOTE, target / NOTE)


def status(env: dict[str, str]) -> str:
    return vaultgit(env, "status", "--porcelain", "--", NOTE).stdout


def test_note_committed_on_the_other_host_is_adopted_here(hosts) -> None:
    agent, agent_vault, laptop, laptop_vault = hosts
    (agent_vault / NOTE).write_text("second\n")
    assert run("commit", "Update", "note", "--", NOTE, env=agent).returncode == 0
    sync(agent_vault, laptop_vault)
    assert status(laptop) == f" M {NOTE}\n"
    result = run("adopt", "--", NOTE, env=laptop)
    assert result.returncode == 0, result.stderr
    assert f"adopted from agent-host: {NOTE}" in result.stdout
    assert status(laptop) == ""
    subject = vaultgit(laptop, "log", "-1", "--format=%s").stdout.strip()
    assert subject == "Adopt notes committed on agent-host"


def listing(laptop_vault: Path) -> Path:
    return laptop_vault.resolve().parent / "Backups/vault-head-agent-host.json"


def test_open_change_stays_another_sessions_change(hosts) -> None:
    agent, agent_vault, laptop, laptop_vault = hosts
    (agent_vault / "other.md").write_text("synced\n")
    assert run("commit", "Add", "other", "--", "other.md", env=agent).returncode == 0
    sync(agent_vault, laptop_vault)
    shutil.copy2(agent_vault / "other.md", laptop_vault / "other.md")
    (laptop_vault / NOTE).write_text("open edit here\n")
    # An edit made here before the other host's commit is older than the listing.
    committed = json.loads(listing(laptop_vault).read_text())["committed"]
    os.utime(laptop_vault / NOTE, (committed - 60, committed - 60))
    head = vaultgit(laptop, "rev-parse", "HEAD").stdout
    result = run("adopt", "--", NOTE, "other.md", env=laptop)
    assert result.returncode == 1
    assert f"left: {NOTE} (different content)" in result.stdout
    assert "adopted from agent-host: other.md" in result.stdout
    assert status(laptop) == f" M {NOTE}\n"
    assert vaultgit(laptop, "diff", "--cached", "--name-only").stdout == ""
    names = vaultgit(laptop, "show", "--name-only", "--format=", "HEAD").stdout.split()
    assert names == ["other.md"] and vaultgit(laptop, "rev-parse", "HEAD~1").stdout == head


def test_staged_version_of_the_note_is_kept(hosts) -> None:
    agent, agent_vault, laptop, laptop_vault = hosts
    (laptop_vault / NOTE).write_text("staged here\n")
    vaultgit(laptop, "add", "--", NOTE)
    (agent_vault / NOTE).write_text("second\n")
    assert run("commit", "Update", "note", "--", NOTE, env=agent).returncode == 0
    sync(agent_vault, laptop_vault)
    result = run("adopt", "--", NOTE, env=laptop)
    assert result.returncode == 1
    assert f"left: {NOTE} (staged change)" in result.stdout
    assert vaultgit(laptop, "show", f":{NOTE}").stdout == "staged here\n"


def test_missing_or_own_listing_proves_nothing(hosts) -> None:
    agent, agent_vault, laptop, laptop_vault = hosts
    (agent_vault / NOTE).write_text("second\n")
    assert run("commit", "Update", "note", "--", NOTE, env=agent).returncode == 0
    sync(agent_vault, laptop_vault)
    proof = listing(laptop_vault)
    own = proof.with_name("vault-head-laptop.json")
    own.write_text(proof.read_text().replace('"alias": "agent-host"', '"alias": "laptop"'))
    proof.unlink()
    for _ in ("own listing", "no listing at all"):
        result = run("adopt", "--", NOTE, env=laptop)
        assert result.returncode == 1
        assert f"left: {NOTE} (no listing)" in result.stdout
        assert status(laptop) == f" M {NOTE}\n"
        own.unlink(missing_ok=True)


def test_content_restored_after_the_listing_is_not_proven(hosts) -> None:
    """A later edit on either host that brings back listed bytes is still an open change."""
    agent, agent_vault, laptop, laptop_vault = hosts
    (agent_vault / NOTE).write_text("second\n")
    assert run("commit", "Update", "note", "--", NOTE, env=agent).returncode == 0
    committed = json.loads(listing(laptop_vault).read_text())["committed"]
    (laptop_vault / NOTE).write_text("second\n")
    os.utime(laptop_vault / NOTE, (committed + 60, committed + 60))
    result = run("adopt", "--", NOTE, env=laptop)
    assert result.returncode == 1
    assert f"left: {NOTE} (changed after the listing)" in result.stdout
    assert status(laptop) == f" M {NOTE}\n"


def test_named_commit_writes_the_listing_and_warns_without_an_alias(hosts) -> None:
    agent, agent_vault, _, laptop_vault = hosts
    proof = listing(laptop_vault)
    written = json.loads(proof.read_text())
    blob = vaultgit(agent, "rev-parse", f"HEAD:{NOTE}").stdout.strip()
    assert written["alias"] == "agent-host" and written["blobs"][NOTE] == blob
    assert written["blobs"]["_system/start.md"]
    before = proof.read_bytes()
    (Path(agent["HOME"]) / ".config/slopmeister/host").unlink()
    (agent_vault / NOTE).write_text("second\n")
    result = run("commit", "Update", "note", "--", NOTE, env=agent)
    assert result.returncode == 0
    assert "commit kept, head listing not written" in result.stderr
    assert proof.read_bytes() == before
    assert vaultgit(agent, "status", "--porcelain").stdout == ""
    (Path(agent["HOME"]) / ".config/slopmeister/host").write_text("agent-host\n")
    shutil.rmtree(proof.parent)
    proof.parent.write_text("not a folder\n")
    (agent_vault / NOTE).write_text("third\n")
    result = run("commit", "Update", "note", "--", NOTE, env=agent)
    assert result.returncode == 0 and "commit kept, head listing not written" in result.stderr
