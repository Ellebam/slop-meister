"""One change at a time against the same public workspace, through the release CLI."""

import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile

from slopmeister.quality import identifiers


def snapshot(root: Path) -> dict:
    return {
        p.relative_to(root): (stat.S_IMODE(p.stat().st_mode), p.read_bytes())
        for p in root.rglob("*")
        if p.is_file()
    }


def exercise(binary: Path, folder: Path) -> None:
    root = folder / "work"
    shutil.copytree("fixtures/minimal-workspace", root)
    home = folder / "home"
    home.mkdir()
    patterns = folder / "patterns"
    env = {
        "HOME": str(home),
        "PATH": "/usr/bin:/bin",
        "SLOPMEISTER_PRIVATE_PATTERNS": str(patterns),
    }

    def run(*args, fails=""):
        result = subprocess.run(
            [binary, *args], cwd=root, env=env, text=True, capture_output=True, timeout=30
        )
        assert result.returncode == int(bool(fails)), (args, result.stderr)
        assert fails in result.stderr and "SYNTHETIC_99" not in result.stderr, result.stderr
        return result.stdout

    run("quality", fails="private identifier patterns")
    patterns.write_text("SYNTHETIC_99\n")
    patterns.chmod(0o600)
    render(root, run)
    run("check")
    faults(root, run)
    references(root, run)
    outgoing(root, folder, env, run)
    installs(root, home, run)
    bots(home, run)


def render(root, run):
    run("render")
    before = snapshot(root / "dist")
    run("render")
    assert snapshot(root / "dist") == before
    output = root / "dist/codex/AGENTS.md"
    output.chmod(0o600)
    run("render", "--check")
    output.chmod(0o700)
    run("render", "--check", fails="dist/codex/AGENTS.md is stale")
    output.chmod(before[Path("codex/AGENTS.md")][0])


def faults(root, run):
    prepare = "src/skills/prepare/SKILL.md"
    publish = "src/skills/publish/SKILL.md"
    for path, old, new, fault in (
        ("plots/beta/plot.md", "Work on beta", "Work on alpha", "duplicate rule body"),
        (prepare, "preparation", "publication", "duplicate owner"),
        (prepare, "## Plan", "## List", "missing ## Plan"),
        (prepare, "render --check", "render --bad", "unknown flag"),
        (prepare, "render --check", "typo --check", "unknown command"),
        (prepare, "#publish", "#wrong", "missing anchor"),
        (prepare, "../publish/SKILL.md#publish", "../../../models.toml", "link outside"),
        (publish, "Run ", "[Loop](../prepare/SKILL.md)\nRun ", "delegation cycle"),
        (publish, "sh reviewed", "sh reviewed\nexit 0", "digest mismatch"),
        (publish, " intact\n```", " intact", "unclosed fence"),
        ("cellar/CUSTOMER.md", "#rule", "#renamed", "missing anchor"),
        ("permissions.toml", '"root", ', "", "command or flag mismatch"),
        ("models.toml", "skill = 1600", "skill = 1", "token budget"),
        ("plots/home/global.md", "#", "#" + ("x" * 5500), "byte budget"),
        ("plots/alpha/plot.md", "alpha", "SYNTHETIC_99", "private identifier"),
        ("dist/agy/AGENTS.md", "#", "# SYNTHETIC_99", "private identifier"),
        ("dist/opencode/AGENTS.md", "#", "# drift", "is stale"),
    ):
        file = root / path
        original = file.read_text()
        assert old in original, (path, old)
        file.write_text(original.replace(old, new, 1))
        if fault == "digest mismatch":
            run("render")
        run("check", fails=fault)
        file.write_text(original)
        if fault == "digest mismatch":
            run("render")


def references(root, run):
    (root / "target-repo").mkdir()
    (root / "target-repo/README.md").write_text("# Build\n")
    with (root / "permissions.toml").open("a") as commands:
        commands.write('"cellar commit" = []\n')
    with (root / "src/skills/prepare/SKILL.md").open("a") as skill:
        skill.write(
            "[Context](../../../cellar/CONTEXT.md#context) and "
            "[Build](../../../target-repo/README.md#build).\n"
            "```md\n[Example](../../../cellar/literal.md)\n```\n"
            "See `slop help` and `slop check --help`.\n"
            "Use `slop check --root=. --json` before `slop cellar commit`.\n"
        )
    run("render")
    run("check")
    for client in ("claude", "codex", "agy", "opencode"):
        text = (root / "dist" / client / "skills/prepare/SKILL.md").read_text()
        assert "(../../../../cellar/CONTEXT.md#context)" in text
        assert "(../../../../target-repo/README.md#build)" in text
        assert "(../../../cellar/literal.md)" in text


def outgoing(root, folder, env, run):
    pr = folder / "body"
    pr.write_text("SYNTHETIC_99\n")
    run("quality", "--pr-text", pr, fails="pr-text:1")
    run("check")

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

    git("init", "-q", "-b", "main")
    git("add", ".")
    git("commit", "-qm", "Start fixture")
    git("update-ref", "refs/remotes/origin/main", "HEAD")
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


def binary_history(root, git, run):
    (root / "sample.bin").write_bytes(b"\0SYNTHETIC_99")
    git("add", "sample.bin")
    git("commit", "-qm", "Write binary fixture")
    short = git("rev-parse", "--short", "HEAD")
    git("rm", "-q", "sample.bin")
    git("commit", "-qm", "Retire fixture")
    assert identifiers.findings(root) == [f"commit:{short}: field identifier"]
    run("quality", fails=f"commit:{short}:")


def installs(root, home, run):
    run("install", "--diff")
    assert not list(home.iterdir())
    run("install")
    assert run("install", "--diff").strip() == "no changes"
    sentinel = home / ".codex/AGENTS.md"
    sentinel.write_text("local edits")
    run("install")
    assert sentinel.read_text() == "local edits"
    run("install", "--reset", ".codex/AGENTS.md")
    assert sentinel.read_bytes() == (root / "dist/codex/AGENTS.md").read_bytes()
    run("install", "--rollback", ".codex/AGENTS.md")
    assert sentinel.read_text() == "local edits"


def bots(home, run):
    bot = home / ".orca/bots/Build | Manager"
    bot.mkdir(parents=True)
    (bot / "bot.json").write_text('{"skillProjects":[]}')
    soul = bot / "SOUL.md"
    soul.write_text("Describe Build | Manager here")
    run("onboard", "--headless", "--step", "bots", "--bot", "Build | Manager", "alpha,beta")
    assert "--managed-by 'bot:Build | Manager'" in soul.read_text()
    assert "Managed plots: alpha, beta" in soul.read_text()
    assert (bot / "skills/prepare/SKILL.md").is_file()
    soul.write_text("private job")
    run("onboard", "--headless", "--step", "bots", "--bot", "Build | Manager", "alpha,beta")
    assert soul.read_text() == "private job"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as scratch:
        exercise(Path(sys.argv[1]).resolve(), Path(scratch).resolve())
