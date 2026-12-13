"""The catalogue selects each declared check in the correct execution layer."""

from contextlib import closing
import os
from pathlib import Path
import sqlite3

from slopmeister.check import catalogue
from slopmeister.session import launch_identity
from tests.support.trees import write


def test_catalogue_never_falls_back_from_the_locked_environment(
    tmp_path: Path, monkeypatch
) -> None:
    monkeypatch.setattr(catalogue, "ROOT", tmp_path)
    checks = catalogue.first_phase() + catalogue.layered_pytest()
    by_id = {item.id: item for item in checks}
    python = str(tmp_path / ".venv/bin/python")
    ruff = str(tmp_path / ".venv/bin/ruff")
    vulture = str(tmp_path / ".venv/bin/vulture")
    assert by_id["ruff"].argv[0] == ruff
    assert by_id["format"].argv[0] == ruff
    assert by_id["typecheck"].argv[0] == python
    assert by_id["vulture"].argv[0] == vulture
    assert by_id["pytest-unit"].argv[0] == python
    assert by_id["pytest-integration"].argv[0] == python
    assert by_id["pytest-native"].argv[0] == python


def test_every_pytest_layer_keeps_grouped_tests_on_one_worker():
    """Escaping bug: a layer on plain load ran grouped process-tree tests beside each other."""
    for item in catalogue.layered_pytest():
        position = item.argv.index("--dist")
        assert item.argv[position + 1] == "loadgroup", item.id


def test_shellcheck_uses_all_inventory_bash_paths_and_excludes_non_bash(tmp_path, monkeypatch):
    bash = (
        "plots/vault/bin/slopmeister-vault",
        "plots/vault/bin/vaultgit",
        "plots/home/bin/op",
        "plots/home/drive/drive-sync.sh",
        "scripts/check.sh",
        "src/skills/example/scripts/check.sh",
    )
    excluded = (
        "plots/vault/bin/vault-lock.py",
        "dist/claude/check.sh",
        "tests/data/check.sh",
        "plots/example-app/skills/example/fixtures/check.sh",
    )
    for path in (*bash, *excluded):
        write(tmp_path, path, "")
    monkeypatch.setattr(catalogue, "ROOT", tmp_path)
    check = next(check for check in catalogue.first_phase() if check.id == "shellcheck")
    assert check.argv == ("shellcheck", "--severity=warning", "--format=gcc", *sorted(bash))
    ruff = next(item for item in catalogue.first_phase() if item.id == "ruff")
    assert "--output-format=concise" in ruff.argv
    for item in catalogue.layered_pytest():
        assert "--tb=short" in item.argv, item.id


def test_unit_writes_never_wait_for_the_disk(tmp_path: Path, monkeypatch) -> None:
    """Escaping bug: a slow runner disk took SQLite and fsync unit tests past the phase limit."""
    with closing(sqlite3.connect(tmp_path / "store.db")) as database:
        assert database.execute("PRAGMA synchronous").fetchone() == (0,)
    # Real os.fsync rejects a negative descriptor with ValueError.
    assert os.fsync(-1) is None
    synced: list[int] = []
    current = os.fsync

    def record(fd: int) -> None:
        synced.append(fd)
        current(fd)

    monkeypatch.setattr(os, "fsync", record)
    launch_identity.replace_bytes(tmp_path / "state.json", b"{}\n")
    assert len(synced) == 1


def _xdist_groups(root: Path, rel: str) -> set[str]:
    import re

    target = root / rel
    files = [target] if target.is_file() else list(target.rglob("*.py"))
    return {
        group
        for path in files
        for group in re.findall(r'xdist_group\("([^"]+)"\)', path.read_text())
    }


def test_integration_shards_partition_every_entry_and_keep_xdist_groups_together() -> None:
    """A split xdist_group or missing shard entry would race or silently skip tests in CI."""
    import pytest

    from slopmeister.check import cli
    from slopmeister.errors import UsageError
    from slopmeister.paths import ROOT

    expected = sorted(
        p.relative_to(ROOT).as_posix() for p in (ROOT / "tests/integration").rglob("test_*.py")
    )
    for total in (3, 4, 5):
        shards = [
            catalogue.shard_targets(ROOT, "integration", (i, total)) for i in range(1, total + 1)
        ]
        expanded = [
            p.relative_to(ROOT).as_posix()
            for shard in shards
            for rel in shard
            for p in (
                [ROOT / rel] if (ROOT / rel).is_file() else sorted((ROOT / rel).rglob("test_*.py"))
            )
        ]
        assert len(expanded) == len(set(expanded)) and sorted(expanded) == expected
        group_shards: dict[str, set[int]] = {}
        for index, shard in enumerate(shards, 1):
            for group in {g for rel in shard for g in _xdist_groups(ROOT, rel)}:
                group_shards.setdefault(group, set()).add(index)
        assert group_shards and all(len(owners) == 1 for owners in group_shards.values()), (
            total,
            group_shards,
        )
    with pytest.raises(UsageError, match="--shard must be K/N"):
        cli.parse(["--ci", "--shard", "5/4"])
    with pytest.raises(UsageError, match="--shard must be K/N"):
        cli.parse(["--ci", "--shard", "²/4"])
    with pytest.raises(UsageError, match="--clean runs no check"):
        cli.parse(["--clean", "--shard", "1/4"])
    with pytest.raises(UsageError, match="selected no tests"):
        catalogue.shard_targets(ROOT, "integration", (1, 2_000_000))


def test_cross_directory_xdist_group_stays_in_one_shard(tmp_path: Path) -> None:
    """Escaping bug: one xdist_group spanning two directories ran across separate CI shards."""
    write(tmp_path, "tests/integration/render/test_a.py", '@pytest.mark.xdist_group("shared")\n')
    write(tmp_path, "tests/integration/claims/test_b.py", '@pytest.mark.xdist_group("shared")\n')
    write(tmp_path, "tests/integration/other/test_c.py", "def test_plain(): pass\n")
    shard_1 = catalogue.shard_targets(tmp_path, "integration", (1, 2))
    shard_2 = catalogue.shard_targets(tmp_path, "integration", (2, 2))
    owners = [
        idx
        for idx, shard in enumerate((shard_1, shard_2), 1)
        if any("render" in p or "claims" in p for p in shard)
    ]
    assert len(owners) == 1
