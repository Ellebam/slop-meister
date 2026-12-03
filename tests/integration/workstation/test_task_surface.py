"""The Task targets and the check catalogue reach the package, with arguments intact."""

import os
from pathlib import Path
import re
import subprocess
from urllib.parse import unquote, urlsplit

import pytest
import yaml

from slopmeister.workstation import cli

ROOT = Path(__file__).resolve().parents[3]
SPACED = "/tmp/vault with spaces"


def dry(*args: str) -> subprocess.CompletedProcess[str]:
    # CI makes Task colour its output, the comparisons are over plain text.
    env = {**os.environ, "NO_COLOR": "1"}
    return subprocess.run(
        ["task", "--dry", *args], cwd=ROOT, capture_output=True, text=True, timeout=30, env=env
    )


def test_check_target_delegates_to_the_runner():
    result = dry("check", "--", "--report", SPACED)
    assert result.returncode == 0
    assert f"bin/slopmeister check --report '{SPACED}'" in result.stderr + result.stdout


def test_tools_target_is_exactly_the_locked_sync():
    assert (dry("tools").stderr + dry("tools").stdout).strip() == "task: [tools] uv sync --locked"


def test_home_install_installs_everything_unless_entries_are_named():
    """Escaping bug, the prompt's removal leaves a bare task home:install that writes nothing."""
    assert "workstation install --all" in dry("home:install").stderr
    named = dry("home:install", "--", ".claude/CLAUDE.md").stderr
    assert "workstation install .claude/CLAUDE.md" in named and "--all" not in named


@pytest.mark.parametrize("arguments", [("check", "--list"), ("workstation", "drift")])
def test_obsolete_vault_argument_is_rejected_before_running_checks(arguments):
    result = subprocess.run(
        [str(ROOT / "bin/slopmeister"), *arguments, SPACED],
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert result.returncode == 2, result.stdout + result.stderr
    assert result.stderr.startswith("usage: slopmeister")
    assert f"unrecognized arguments: {SPACED}" in result.stderr
    assert result.stdout == ""


def test_doctor_still_accepts_an_explicit_vault():
    assert cli._parser().parse_args(["doctor", "--vault", SPACED]).vault == SPACED


def test_vault_targets_reach_the_package_and_preserve_the_separator():
    commit = dry("vault:commit", "--", "One line", "--", "fields/demo/note.md")
    assert commit.returncode == 0
    assert "bin/slopmeister vault commit 'One line' -- fields/demo/note.md" in (
        commit.stderr + commit.stdout
    )
    lint = dry("vault:lint", "--", "--area", "fields/demo")
    assert lint.returncode == 0
    assert "bin/slopmeister vault lint --area fields/demo" in lint.stderr + lint.stdout


@pytest.mark.parametrize("layout", ("source", "symlink", "copy"))
def test_onboarding_links_resolve_from_every_supported_skill_location(tmp_path, layout):
    source = ROOT / "src/skills/workstation/SKILL.md"
    skill = source
    if layout != "source":
        payload = tmp_path / "dist/codex/skills/workstation/SKILL.md"
        payload.parent.mkdir(parents=True)
        payload.write_bytes(source.read_bytes())
        skill = tmp_path / ".agents/skills/workstation/SKILL.md"
        if layout == "symlink":
            skill.parents[2].mkdir()
            skill.parents[1].symlink_to("../dist/codex/skills", target_is_directory=True)
        else:
            skill.parent.mkdir(parents=True)
            skill.write_bytes(source.read_bytes())
    links = re.findall(r"\[[^]\n]*\]\(([^)\n]+)\)", skill.read_text())
    assert links
    for link in links:
        url = urlsplit(link)
        if not url.scheme and url.path:
            assert (skill.parent / unquote(url.path)).exists(), (layout, link)
    local = re.findall(r"`((?:docs|host|examples|slopmeister)/[^`<> ]+)`", skill.read_text())
    assert local and all((ROOT / path).exists() for path in local)


def test_optional_browser_install_is_explicit_pinned_and_uses_the_runtime_prefix():
    result = dry("browser:install")
    assert result.returncode == 0
    command = (result.stderr + result.stdout).split("\n", 1)[1]
    assert "from slopmeister.session.browser_state import data_home" in command
    assert 'npm ci --ignore-scripts --no-audit --no-fund --prefix "$prefix"' in command
    assert 'python3 -m slopmeister.session.playwright.patch "$prefix"' in command
    checked = subprocess.run(["bash", "-n"], input=command, text=True, capture_output=True)
    assert checked.returncode == 0, checked.stderr


class _Unique(yaml.SafeLoader):
    """Task keeps the last of two equal keys, so a duplicate hides the first one silently."""

    def construct_mapping(self, node, deep=False):
        keys = [self.construct_object(key, deep=deep) for key, _ in node.value]
        assert len(keys) == len(set(keys)), [key for key in keys if keys.count(key) > 1]
        return super().construct_mapping(node, deep=deep)


@pytest.mark.parametrize("taskfile", [ROOT / "Taskfile.yml", *sorted(ROOT.glob("taskfiles/*.yml"))])
def test_no_taskfile_repeats_a_key(taskfile):
    """Bug: a second browser:install replaced the first, so its Mac focus patch never ran."""
    yaml.load(taskfile.read_text(), Loader=_Unique)


@pytest.mark.parametrize(
    "task,active,inactive",
    [
        ("grove:doctor", "grove.service", "grove-cleanup.timer"),
        ("board:doctor", "decision-board.service", "decision-board-notify.service"),
    ],
)
def test_a_host_doctor_refuses_each_inactive_unit(tmp_path, task, active, inactive):
    """Bug: one is-active call for two units passed while only one of them ran."""
    doctor = yaml.safe_load((ROOT / "taskfiles/host.yml").read_text())["tasks"][task]["cmds"][0]
    script = doctor.split("<<'DOCTOR'\n", 1)[1].rsplit("\nDOCTOR", 1)[0]
    stubs = {
        "uname": "echo Linux",
        # Like systemctl, is-active succeeds when any named unit is active.
        "systemctl": f'[ "$1" = show ] && {{ echo loaded; exit 0; }}\n'
        f'for unit in "$@"; do [ "$unit" = {active} ] && exit 0; done\nexit 3',
    }
    for name, body in stubs.items():
        (tmp_path / name).write_text(f"#!/bin/bash\n{body}\n")
        (tmp_path / name).chmod(0o755)
    env = {**os.environ, "PATH": f"{tmp_path}:{os.environ['PATH']}"}
    result = subprocess.run(
        ["bash", "-eu"], input=script, capture_output=True, text=True, env=env, timeout=30
    )
    assert result.returncode == 1
    assert result.stderr.strip() == f"{task}: FAIL {inactive} is inactive"
