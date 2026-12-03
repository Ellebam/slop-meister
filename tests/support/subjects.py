"""Build frozen directory subjects for reviewer and tester fixtures."""

import json
from pathlib import Path

from slopmeister.vault import subject


def freeze(root: Path, files: list[dict], destination: Path) -> subject.DirectorySubject:
    """Write one canonical immutable subject manifest outside its source tree."""
    root = root.resolve(strict=True)
    payload = {
        "version": 1,
        "root": str(root),
        "files": files,
        "tree_sha256": subject.tree_digest(root),
    }
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(payload, sort_keys=True, separators=(",", ":")) + "\n")
    return subject.load(destination)
