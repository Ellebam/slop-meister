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

    def run(*args, fails="", answer=""):
        result = subprocess.run(
            [binary, *args],
            cwd=root,
            env=env,
            text=True,
            input=answer,
            capture_output=True,
            timeout=30,
        )
        assert result.returncode == int(bool(fails)), (args, result.stderr)
        assert fails in result.stderr and "SYNTHETIC_99" not in result.stderr, result.stderr
        if answer:
            assert "Back up and replace" in result.stderr, result.stderr
        return result.stdout

    run("quality", fails="private identifier patterns")
    patterns.write_text("SYNTHETIC_99\n")
    patterns.chmod(0o600)
    render(root, run)
    run("check")
    faults(root, run)
    references(root, run)
    env["HOME"] = str(folder / "validation")
    manifest(folder / "validation", run)
    env["HOME"] = str(home)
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
    overlay(root, run)


def overlay(root, run):
    notes = root / "plots/alpha/skills/prepare/notes.md"
    notes.parent.mkdir(parents=True)
    notes.write_text("# Extra\n")
    run("render")
    run("check")
    for client in ("claude", "codex", "agy", "opencode"):
        delivered = root / "dist" / client / "targets/alpha/skills/prepare/SKILL.md"
        assert "(../../../../skills/publish/SKILL.md#publish)" in delivered.read_text()
        target = (delivered.parent / "../../../../skills/publish/SKILL.md").resolve(strict=True)
        assert target == (root / "dist" / client / "skills/publish/SKILL.md").resolve(strict=True)
        assert (delivered.parent / "notes.md").is_file()
        assert (
            "(../publish/SKILL.md#publish)"
            in (root / "dist" / client / "skills/prepare/SKILL.md").read_text()
        )
    overlay_faults(root, notes, run)


def overlay_faults(root, notes, run):
    prepare = root / "src/skills/prepare/SKILL.md"
    original = prepare.read_text()
    prepare.write_text(original.replace("#publish", "#wrong", 1))
    run("render")
    run("check", fails="missing anchor")
    prepare.write_text(original)
    for bad in ("../../../../../../../patterns", "../../../../../../models.toml"):
        notes.write_text(f"# Extra\n\nRead [Outside]({bad}).\n")
        run("render")
        run("check", fails="link outside")
    shutil.rmtree(root / "plots/alpha/skills")
    run("render")
    run("check")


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
    manifest = home / ".config/slop/overlay/bots.toml"
    before = manifest.read_bytes()
    assert b"Build | Manager" in before and b"alpha" in before
    assert "--managed-by 'bot:Build | Manager'" in soul.read_text()
    assert "Managed plots: alpha, beta" in soul.read_text()
    assert (bot / "skills/prepare/SKILL.md").is_file()
    soul.write_text("private job")
    run("onboard", "--headless", "--step", "bots", "--bot", "Build | Manager", "alpha,beta")
    assert soul.read_text() == "private job"
    assert manifest.read_bytes() == before


def manifest(home, run):
    overlay = home / ".config/slop/overlay"
    (overlay / "bots").mkdir(parents=True)
    overlay.chmod(0o700)
    (overlay / "bots/shop.md").write_text("You run the shop.\n")
    (overlay / "bots/bot.md").write_text("Shared rules.\n")
    path = overlay / "bots.toml"
    source = """version = 1
global = "plots/home/global.md"
shared = "bots/bot.md"

[[bots]]
name = "shopbot"
host = "mac"
role = "plot"
plots = ["alpha"]
skills = ["prepare"]
tool = "agy"
model = "default"
job = "bots/shop.md"
"""
    template = overlay / "plots/template"
    template.mkdir(parents=True)
    (template / "plot.toml").write_text('[plot]\nopen-points = ["target"]\n')
    for old, new, fault in (
        ("alpha", "missing", "9: unknown plot"),
        ("alpha", "template", "9: template plot"),
        ("prepare", "missing", "10: unknown skill"),
        ("shop.md", "missing.md", "13: missing or unsafe job"),
        ("shop.md", "../shop.md", "13: missing or unsafe job"),
        ("shopbot", "-flag", "6: invalid bot name"),
    ):
        path.write_text(source.replace(old, new))
        run("check", fails=f"bots.toml:{fault}")
    path.write_text(source + "[[bots]]" + source.split("[[bots]]")[1].replace("shopbot", "other"))
    run("check", fails="bots.toml:18: duplicate plot owner")
    path.write_text(source)
    run("check")
    install_manifest(home, overlay, run)


def install_manifest(home, overlay, run):
    (overlay.parent / "host").write_text("mac\n")
    (overlay.parent / "host").chmod(0o600)
    output = run("onboard", "--step", "bots", "--headless")
    assert "orca bot create --offer" in output and "Describe shopbot here" in output
    assert "--agent 'antigravity'" in run("install")
    assert not (home / ".orca/bots").exists()
    bot = home / ".orca/bots/shopbot-123"
    bot.mkdir(parents=True)
    (bot / "bot.json").write_text('{"name":"shopbot","id":"123","skillProjects":[]}')
    soul = bot / "SOUL.md"
    starter = "Describe shopbot here"
    soul.write_text(starter)
    assert "shopbot-123/SOUL.md" in run("install", "--diff")
    assert soul.read_text() == starter
    run("install")
    assert soul.read_text() == "You run the shop.\n\nShared rules.\n"
    assert (bot / "skills/prepare/SKILL.md").is_file()
    assert not (bot / "skills/publish").exists()
    assert run("install").strip() == "no changes"
    assert run("install", "--diff").strip() == "no changes"
    diagnose_skills(bot, home.parent / "work/dist/claude/skills", run)
    protect_job(home, overlay, run, soul, starter)
    diagnose_bots(bot, run, soul)


def diagnose_skills(bot, inventory, run):
    link = bot / "skills/prepare"
    assert link.resolve(strict=True) == inventory / "prepare"
    assert "bots: ok" in run("doctor")
    link.unlink()
    report = run("doctor")
    assert "missing 1" in report and "bots: problem" in report, report
    link.mkdir()
    report = run("doctor")
    assert "collisions 1" in report and "bots: problem" in report, report
    link.rmdir()
    run("install")
    hidden = inventory.rename(inventory.with_name("hidden"))
    report = run("doctor")
    assert "skill inventory unknown" in report and "bots: problem" in report, report
    hidden.rename(inventory)
    assert "bots: ok" in run("doctor")


def protect_job(home, overlay, run, soul, starter):
    (overlay.parent / "host").write_text("other\n")
    soul.write_text(starter)
    run("install")
    assert soul.read_text() == starter
    report = run("doctor")
    assert "wrong host, assigned to mac" in report and "check the local alias" in report, report
    assert "placeholder job for shopbot" in report and "bots: problem" in report, report
    (overlay.parent / "host").write_text("mac\n")
    (overlay.parent / "host").chmod(0o600)
    soul.write_text(starter + "\nCustom job")
    run("install")
    target = str(soul.relative_to(home))
    custom = soul.read_bytes()
    assert custom.endswith(b"Custom job")
    run("install", "--reset", target, answer="no\n")
    assert soul.read_bytes() == custom
    run("install", "--reset", target, answer="yes\n")
    assert soul.read_text().startswith("You run the shop.")
    run("install", "--rollback", target)
    run("install")
    assert soul.read_bytes() == custom


def diagnose_bots(bot, run, soul):
    long = (
        "# shopbot\n\nDescribe shopbot here: what it is for, "
        "how it talks, and what it must never do.\n"
    )
    soul.write_text(long)
    report = run("doctor")
    assert "linked 1, missing 0" in report and "missing or placeholder job" in report, report
    run("install")
    assert soul.read_text().startswith("You run the shop.")
    assert "missing or placeholder job" not in run("doctor")
    other = bot.parent / "chief"
    other.mkdir()
    (other / "bot.json").write_text('{"name":"chief"}')
    (other / "SOUL.md").write_text("Personal job")
    run("install")
    report = run("doctor")
    assert "bot chief: undeclared, run slop onboard --step bots" in report, report
    assert "bots: problem" in report and not (other / "skills").exists()
    assert (other / "SOUL.md").read_text() == "Personal job"
    (other / "SOUL.md").write_text("Describe chief here")
    assert "placeholder job for chief, run slop onboard --step bots" in run("doctor")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as scratch:
        exercise(Path(sys.argv[1]).resolve(), Path(scratch).resolve())
