"""Exercise the outgoing scan in disposable repositories through the real CLI."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

from slopmeister.quality import identifiers


def commands(root, env):
    def git(*args):
        return subprocess.run(
            ["git", "-c", "user.name=Sample", "-c", "user.email=sample@example.invalid", *args],
            cwd=root,
            env=env,
            text=True,
            capture_output=True,
            check=True,
            timeout=30,
        ).stdout.strip()

    return git


def outgoing(root, folder, env, run):
    pr = folder / "body"
    pr.write_text("SYNTHETIC_99\n")
    run("quality", "--pr-text", pr, fails="pr-text:1")
    run("check")

    git = commands(root, env)
    git("init", "-q", "-b", "main")
    git("add", ".")
    git("commit", "-qm", "Start fixture")
    git("update-ref", "refs/remotes/origin/main", "HEAD")
    run("quality", fails="origin/HEAD")
    git("symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
    git("switch", "-qc", "candidate")
    os.environ["SLOPMEISTER_PRIVATE_PATTERNS"] = str(folder / "patterns")
    assert identifiers.findings(root, pr) == ["pr-text:1: field identifier"]
    prepare = "src/skills/prepare/SKILL.md"
    file = root / prepare
    original = file.read_bytes()
    file.write_bytes(original + b"SYNTHETIC_99\n")
    line = len(file.read_bytes().splitlines())
    assert identifiers.findings(root) == [f"{prepare}:{line}: field identifier"]
    run("quality", fails=f"{prepare}:{line}:")
    file.write_bytes(original)
    run("quality")
    binary_history(root, git, run)
    bundle_history(folder, env, run)


def binary_history(root, git, run):
    (root / ".gitattributes").write_text("sample.txt -diff\n")
    git("add", ".gitattributes")
    for name, data in (("sample.bin", b"\0SYNTHETIC_99"), ("sample.txt", b"SYNTHETIC_99")):
        (root / name).write_bytes(data)
        git("add", name)
        git("commit", "-qm", "Write fixture")
        short = git("rev-parse", "--short", "HEAD")
        git("rm", "-q", name)
        git("commit", "-qm", "Retire fixture")
        # Rust scans raw bytes. Python skips binary content but still checks text hidden by Git.
        expected = [] if name == "sample.bin" else [f"commit:{short}: field identifier"]
        assert identifiers.findings(root) == expected
        run("quality", fails=f"commit:{short}:")


def bundle_history(folder, env, run):
    repo = folder / "app"
    repo.mkdir()

    git = commands(repo, env)
    git("init", "-q", "--object-format=sha256", "-b", "trunk")
    git("commit", "--allow-empty", "-qm", "Start")
    git("update-ref", "refs/remotes/origin/trunk", "HEAD")
    git("symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk")
    git("switch", "-qc", "candidate")
    dil = repo / "host/dil"
    dil.mkdir(parents=True)
    for name in ("bloom.js.gz", "build.mjs", "hashes.json"):
        shutil.copyfile(Path("host/dil") / name, dil / name)
    git("add", ".")
    git("commit", "-qm", "Reviewed bundle")
    scan = ("quality", "--inventory", "--root", repo)
    run(*scan)
    tamper(dil, git, run, scan)


def tamper(dil, git, run, scan):
    source = dil / "build.mjs"
    original = source.read_bytes()
    source.write_bytes(b"SYNTHETIC_99")
    run(*scan, fails="private identifier")
    source.write_bytes(original)
    bundle = dil / "bloom.js.gz"
    bundle.write_bytes(b"replacement")
    manifest = dil / "hashes.json"
    hashes = json.loads(manifest.read_text())
    hashes["hashes"]["host/dil/bloom.js.gz"] = hashlib.sha256(bundle.read_bytes()).hexdigest()
    manifest.write_text(json.dumps(hashes))
    run(*scan, fails="unreviewed bundle")
    git("add", "host/dil")
    git("restore", "--worktree", "--source=HEAD", "host/dil")
    run(*scan, fails="unreviewed bundle")
    git("commit", "-qm", "Unreviewed")
    git("commit", "-qam", "Restore")
    run(*scan, fails="unreviewed bundle")
