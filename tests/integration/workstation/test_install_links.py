"""Home installation refuses linked destinations without touching foreign files."""

import re
import shutil

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.paths import ROOT
from slopmeister.workstation import doctor, drift, host, install, manifest, orca, state
from tests.support.workstation import machine
from tests.support.workstation import workstation as run_workstation

NAME = ".local/bin/op"


def workstation(home, binaries, *args, XDG_DATA_HOME=None):
    """Run the command with a canonical data directory, which the browser tool needs at import."""
    return run_workstation(
        home, binaries, *args, XDG_DATA_HOME=XDG_DATA_HOME or str(home.parent / "xdg")
    )


ENTRY = next(entry for entry in manifest.COMMON if entry.destination == NAME)


@pytest.fixture(
    params=[
        (part, kind) for part in ("entry", "parent") for kind in ("existing", "equal", "dangling")
    ]
)
def linked_home(tmp_path, request):
    home, binaries = machine(tmp_path)
    part, kind = request.param
    outside = tmp_path / "outside"
    if part == "entry" or kind != "dangling":
        outside.mkdir()
    target = outside / ("op" if part == "entry" else "bin/op")
    original = ENTRY.expected(home) if kind == "equal" else b"FOREIGN_ONLY_CONTENT\n"
    if kind != "dangling":
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(original)
        target.chmod(0o640)
    link = home / (NAME if part == "entry" else ".local")
    if part == "parent":
        shutil.rmtree(link)
    link.parent.mkdir(parents=True, exist_ok=True)
    link.symlink_to(target if part == "entry" else outside, target_is_directory=part == "parent")
    return home, binaries, link, target, original if kind != "dangling" else None


def test_selected_batch_refuses_links_before_any_install_or_backup(linked_home):
    home, binaries, link, target, original = linked_home
    ordinary = home / ".claude/CLAUDE.md"
    ordinary.parent.mkdir()
    ordinary.write_bytes(b"keep ordinary entry\n")
    result = workstation(home, binaries, "install", ".claude/CLAUDE.md", NAME)
    assert result.returncode != 0 and "unsafe symlink" in result.stderr
    assert "Resolve the link before retrying" in result.stderr
    assert ordinary.read_bytes() == b"keep ordinary entry\n"
    assert (target.read_bytes() if target.exists() else None) == original
    assert original is None or target.stat().st_mode & 0o777 == 0o640
    assert link.is_symlink() and not (home / install.BACKUP_ROOT).exists()


def test_diff_reports_link_drift_without_reading_foreign_content(linked_home):
    home, binaries, _, _, _ = linked_home
    result = workstation(home, binaries, "diff")
    assert result.returncode == 0
    assert f"unsafe symlink: {NAME}" in result.stdout
    assert "FOREIGN_ONLY_CONTENT" not in result.stdout + result.stderr
    item = next(item for item in state.items(home) if item.name == NAME)
    assert item.pending and item.status == "unsafe symlink"
    row = doctor._home_install(home, set())
    assert row.status == "problem" and f"unsafe symlink: {NAME}" in row.evidence


def test_drift_reports_link_as_unsafe_instead_of_unchanged(linked_home, capsys):
    home = linked_home[0]
    assert drift._home_install(home) > 0
    assert f"unsafe symlink: ~/{NAME}" in capsys.readouterr().out


def test_unselected_link_does_not_block_an_unrelated_named_install(linked_home):
    home, binaries, link, target, original = linked_home
    result = workstation(home, binaries, "install", ".claude/CLAUDE.md")
    assert result.returncode == 0, result.stderr
    assert (home / ".claude/CLAUDE.md").is_file() and link.is_symlink()
    assert (target.read_bytes() if target.exists() else None) == original


def test_alias_above_selected_home_remains_supported(tmp_path):
    real = tmp_path / "real"
    real.mkdir()
    home, binaries = machine(real)
    alias = tmp_path / "alias"
    alias.symlink_to(real, target_is_directory=True)
    result = workstation(alias / "home", binaries, "install", NAME, XDG_DATA_HOME=str(real / "xdg"))
    assert result.returncode == 0, result.stderr
    assert (home / NAME).read_bytes() == ENTRY.expected(home)


@pytest.mark.parametrize("name", (manifest.CODEX_CONFIG, orca.NAME, manifest.APPLET))
def test_special_entries_refuse_links_before_another_selected_write(tmp_path, monkeypatch, name):
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "darwin")
    home, binaries = machine(tmp_path)
    destination = home / name
    if destination.exists():
        destination.unlink()
    destination.parent.mkdir(parents=True, exist_ok=True)
    target = tmp_path / "foreign"
    target.write_text(
        '{"settings": {}}' if name == orca.NAME else "model_context_window = 872000\n"
    )
    destination.symlink_to(target)
    before = target.read_bytes()
    result = workstation(home, binaries, "install", name, ".claude/CLAUDE.md")
    assert result.returncode != 0 and "unsafe symlink" in result.stderr
    assert target.read_bytes() == before and destination.is_symlink()
    assert not (home / ".claude").exists()
    assert not (home / install.BACKUP_ROOT).exists()


@pytest.mark.parametrize("linked", ("entry", "parent"))
def test_linked_backup_destination_refuses_before_either_file_changes(
    tmp_path, monkeypatch, linked
):
    home, _ = machine(tmp_path)
    destination = home / NAME
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_bytes(b"original installed bytes\n")
    backups = home / install.BACKUP_ROOT / "fixed"
    target = tmp_path / "outside" / ("saved" if linked == "entry" else "bin/op")
    target.parent.mkdir(parents=True)
    target.write_bytes(b"foreign backup bytes\n")
    link = backups / (NAME if linked == "entry" else ".local")
    link.parent.mkdir(parents=True)
    link.symlink_to(target if linked == "entry" else target.parent.parent)
    monkeypatch.setattr(install, "backup_dir", lambda _: backups)
    with pytest.raises(SlopmeisterError, match="unsafe symlink"):
        install.install(home, {NAME})
    assert destination.read_bytes() == b"original installed bytes\n"
    assert target.read_bytes() == b"foreign backup bytes\n" and link.is_symlink()


def _expand(tokens: set[str]) -> set[str]:
    groups = manifest.groups()
    expanded = set()
    for token in tokens:
        if token in groups:
            expanded.update(groups[token])
        else:
            expanded.add(token)
    return expanded


def test_the_documented_common_install_names_every_common_entry():
    """Bug: the common command omitted prompt_signal.py, so every prompt hook failed to import."""
    guide = (ROOT / "docs/home-install.md").read_text()
    command = re.search(r"```bash\ntask home:install -- (.*?)```", guide, re.S)
    later = re.search(r"\| History after initialization \|([^\n]*)", guide)
    assert command and later
    named = _expand(set(command[1].split()) | set(re.findall(r"`([^`]+)`", later[1])))
    assert [entry.destination for entry in manifest.COMMON if entry.destination not in named] == []


def test_the_guide_names_every_entry_the_doctor_requires(tmp_path):
    """Bug: the guide left out the agy files and bot reads, so a home it built failed the doctor."""
    guide = (ROOT / "docs/home-install.md").read_text()
    commands = re.findall(r"task home:install -- ([^`]*)", guide)
    rows = "".join(re.findall(r"\n\|[^|\n]+\|([^\n]*)", guide))
    named = _expand(
        {word for command in commands for word in command.split()}
        | set(re.findall(r"`([^`]+)`", rows))
        | set(re.findall(r"select `([^`\n]+)` instead", guide))
    )
    _, _, optional = host.home_setup(tmp_path)
    # docs/orca.md owns Orca's managed settings entry.
    required = {item.name for item in state.items(tmp_path)} - optional - {orca.NAME}
    assert sorted(required - named) == []


def test_checkout_link_can_be_repaired_but_its_parent_cannot_redirect_install(tmp_path):
    """The ordinary link check refused the installer's own link after moving a checkout."""
    home, binaries = machine(tmp_path)
    name = ".slopmeister/checkout"
    link = home / name
    link.parent.mkdir(exist_ok=True)
    link.symlink_to(tmp_path / "moved")
    result = workstation(home, binaries, "install", name)
    assert result.returncode == 0, result.stderr
    assert link.is_symlink() and (link / "bin/slopmeister").is_file()
    link.parent.rename(tmp_path / "saved")
    outside = tmp_path / "outside"
    outside.mkdir()
    link.parent.symlink_to(outside)
    result = workstation(home, binaries, "install", name, ".claude/CLAUDE.md")
    assert result.returncode != 0 and "unsafe symlink" in result.stderr
    assert not list(outside.iterdir()) and not (home / ".claude/CLAUDE.md").exists()
