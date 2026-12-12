"""Every gate once, with its layer. Portable runs in CI, native only on a workstation."""

from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
import re

from slopmeister.check.jobs import Check
from slopmeister.errors import UsageError
from slopmeister.paths import ROOT
from slopmeister.quality import inventory

PYTEST_FLAGS = ("-m", "pytest", "-q", "-p", "no:cacheprovider", "--tb=short")
XDIST_GROUP = re.compile(r"""xdist_group\(\s*['"]([^'"]+)['"]""")
# Measured relative weights (worker-seconds) for deterministic LPT sharding of tests/integration.
INTEGRATION_WEIGHTS = {
    "launch": 129,
    "session": 47,
    "review": 32,
    "check": 30,
    "claims": 30,
    "workstation": 27,
    "vault": 25,
    "removal": 23,
    "render": 20,
    "install": 16,
    "slots": 13,
    "spine": 7,
    "board": 5,
    "dispatch": 5,
    "plots": 2,
    "quality": 2,
    "bloom": 2,
}
FILE_WEIGHTS = {
    "launch/test_reload.py": 15,
    "launch/test_repositories.py": 11,
    "launch/test_abandon.py": 10,
    "launch/test_redispatch.py": 7,
    "launch/test_opencode.py": 6,
    "launch/test_agy.py": 6,
    "launch/test_repository_delivery.py": 5,
    "launch/test_slot_dispatch.py": 5,
    "launch/test_repositories_tools.py": 5,
    "launch/test_closure.py": 4,
    "launch/test_permission.py": 4,
    "launch/test_manager_route.py": 4,
    "launch/test_redispatch_refusals.py": 3,
    "launch/test_agy_denies.py": 3,
    "launch/test_mailbox_startup.py": 3,
}


def python() -> str:
    """The interpreter in the repository's locked development environment."""
    return str(ROOT / ".venv" / "bin" / "python")


def tool(name: str) -> str:
    return str(ROOT / ".venv" / "bin" / name)


def _cluster_root[T](parent: dict[T, T], item: T) -> T:
    while parent[item] != item:
        parent[item] = parent[parent[item]]
        item = parent[item]
    return item


def _unit_groups(root: Path, paths: tuple[str, ...]) -> set[str]:
    groups: set[str] = set()
    for rel in paths:
        target = root / rel
        files = [target] if target.is_file() else sorted(target.rglob("test_*.py"))
        for item in files:
            groups.update(XDIST_GROUP.findall(item.read_text(encoding="utf-8", errors="ignore")))
    return groups


def _merge_shared_groups(
    root: Path, units: list[tuple[int, tuple[str, ...]]]
) -> list[tuple[int, tuple[str, ...]]]:
    parent = {index: index for index in range(len(units))}
    owners: dict[str, int] = {}
    for index, (_, paths) in enumerate(units):
        for group in _unit_groups(root, paths):
            first = owners.setdefault(group, index)
            parent[_cluster_root(parent, index)] = _cluster_root(parent, first)
    grouped: dict[int, list[int]] = defaultdict(list)
    for index in range(len(units)):
        grouped[_cluster_root(parent, index)].append(index)
    return [
        (
            sum(units[index][0] for index in members),
            tuple(sorted(path for index in members for path in units[index][1])),
        )
        for members in grouped.values()
    ]


def _split_units(directory: Path, layer_dir: Path, layer: str) -> list[tuple[int, tuple[str, ...]]]:
    """Partition one heavy directory into xdist_group-safe file clusters."""
    files = sorted(directory.rglob("test_*.py"))
    parent = {item: item for item in files}
    owners: dict[str, Path] = {}
    for item in files:
        for group in XDIST_GROUP.findall(item.read_text(encoding="utf-8", errors="ignore")):
            first = owners.setdefault(group, item)
            parent[_cluster_root(parent, item)] = _cluster_root(parent, first)
    clusters: dict[Path, list[Path]] = defaultdict(list)
    for item in files:
        clusters[_cluster_root(parent, item)].append(item)
    units: list[tuple[int, tuple[str, ...]]] = []
    for members in clusters.values():
        rels = [item.relative_to(layer_dir).as_posix() for item in sorted(members)]
        weight = sum(FILE_WEIGHTS.get(rel, 2) for rel in rels)
        units.append((weight, tuple(f"tests/{layer}/{rel}" for rel in rels)))
    return units


def shard_targets(root: Path, layer: str, shard: tuple[int, int]) -> tuple[str, ...]:
    """Deterministic LPT partition of layer targets, keeping every xdist_group intact."""
    index, total = shard
    if index < 1 or total < 1 or index > total:
        raise UsageError(f"--shard must be K/N with 1 <= K <= N, got {index}/{total}")
    layer_dir = root / "tests" / layer
    entries = sorted(
        item
        for item in layer_dir.iterdir()
        if (item.is_dir() and item.name != "__pycache__")
        or (item.is_file() and item.name.startswith("test_") and item.suffix == ".py")
    )
    average = sum(INTEGRATION_WEIGHTS.get(item.name, 1) for item in entries) / total
    units: list[tuple[int, tuple[str, ...]]] = []
    for item in entries:
        weight = INTEGRATION_WEIGHTS.get(item.name, 1)
        if item.is_dir() and weight > average:
            units.extend(_split_units(item, layer_dir, layer))
        else:
            units.append((weight, (f"tests/{layer}/{item.name}",)))
    units = _merge_shared_groups(root, units)
    if total > len(units):
        raise UsageError(f"--shard {index}/{total} selected no tests under tests/{layer}")
    units.sort(key=lambda unit: (-unit[0], unit[1][0]))
    buckets: list[list[str]] = [[] for _ in range(total)]
    loads = [0] * total
    for weight, paths in units:
        slot = min(range(total), key=lambda i: (loads[i], i))
        buckets[slot].extend(paths)
        loads[slot] += weight
    return tuple(buckets[index - 1])


def pytest_layer(layer: str, shard: tuple[int, int] | None = None) -> tuple[str, ...]:
    # loadgroup keeps every xdist_group on one worker, so its tests never overlap.
    targets = shard_targets(ROOT, layer, shard) if shard else (f"tests/{layer}",)
    return (python(), *PYTEST_FLAGS, *targets, "-n", "auto", "--dist", "loadgroup")


def shell_files() -> tuple[str, ...]:
    return tuple(
        str(source.path.relative_to(ROOT))
        for source in inventory.sources(ROOT)
        if source.language == "bash"
    )


def first_phase() -> list[Check]:
    return [
        Check(
            "ruff",
            (tool("ruff"), "check", "--output-format=concise", "."),
            kind="lint",
            phase="first",
        ),
        Check("format", (tool("ruff"), "format", "--check", "."), kind="lint", phase="first"),
        Check(
            "typecheck",
            (python(), "-m", "slopmeister.check.typecheck"),
            kind="lint",
            phase="first",
        ),
        Check("vulture", (tool("vulture"),), kind="lint", phase="first"),
        Check(
            "shellcheck",
            ("shellcheck", "--severity=warning", "--format=gcc", *shell_files()),
            kind="lint",
            phase="first",
        ),
        Check("quality", ("bin/slopmeister", "quality"), kind="quality", phase="first", seconds=4),
        Check("render", ("bin/slopmeister", "render", "--check"), kind="quality", phase="first"),
    ]


def layered_pytest(shard: tuple[int, int] | None = None) -> list[Check]:
    return [
        Check("pytest-unit", pytest_layer("unit"), seconds=2),
        Check("pytest-integration", pytest_layer("integration", shard), seconds=20),
        Check("pytest-native", pytest_layer("native"), layer="native", seconds=10),
    ]


@dataclass(frozen=True)
class Selection:
    layer: str = "all"
    kind: str = "all"
    skip: frozenset[str] = frozenset()
    shard: tuple[int, int] | None = None
    include_mutate: bool = False

    def keeps(self, check: Check) -> bool:
        return (
            self.layer in ("all", check.layer)
            and self.kind in ("all", check.kind)
            and check.id not in self.skip
        )


def catalogue(selection: Selection | None = None) -> list[Check]:
    selection = selection or Selection()
    checks = first_phase() + layered_pytest(selection.shard)
    checks.append(
        Check("drift", ("bin/slopmeister", "workstation", "drift"), layer="native", phase="last")
    )
    if selection.include_mutate:
        checks.append(Check("mutate", ("bin/slopmeister", "mutate"), layer="native", phase="last"))
    unknown = selection.skip - {check.id for check in checks}
    if unknown:
        raise UsageError(f"--skip names no check: {', '.join(sorted(unknown))}")
    selected = [check for check in checks if selection.keeps(check)]
    if selection.shard and not any(check.id == "pytest-integration" for check in selected):
        raise UsageError("--shard requires pytest-integration to be selected")
    return selected


def describe(checks: list[Check]) -> list[str]:
    return [f"{check.layer:<9} {check.kind:<8} {check.phase:<9} {check.id}" for check in checks]
