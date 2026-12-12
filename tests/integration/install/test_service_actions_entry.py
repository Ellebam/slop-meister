"""The absolute selected entry passes raw argv to the fixed supervisor."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

import pytest

from tests.integration.install.helpers import ROOT, copy_file_owner, profile

SOURCE = ROOT / "slopmeister/session/service_actions"
PYTHON = (sys.executable, "-E", "-s", "-S")
SYSTEM_TEMP = Path("/private/tmp" if sys.platform == "darwin" else "/tmp")
PRINTED: list[Path] = []


@pytest.fixture(autouse=True)
def _remove_printed_read_folders():
    """Reads write to the shared system root, so a test removes only the folders it printed."""
    yield
    while PRINTED:
        folder = PRINTED.pop()
        if (
            folder.exists()
            and folder.parent == SYSTEM_TEMP
            and folder.name.startswith("slopmeister-read.")
        ):
            shutil.rmtree(folder)


def _printed(stdout: str) -> Path:
    folder = Path(json.loads(stdout)["result_file"]).parent
    PRINTED.append(folder)
    return folder


def _stub(tmp_path, action, supervisor):
    copy_file_owner(folder := tmp_path / action)
    (folder / "service_actions").mkdir(parents=True)
    shutil.copyfile(SOURCE / "entry.py", folder / "entry.py")
    (folder / "service_actions/__init__.py").write_text("")
    (folder / "service_actions/supervisor.py").write_text(supervisor)
    return folder / "entry.py"


def _read(entry, tmp_path, *selector):
    """One read as a session runs it, with the launcher's private scratch as TMPDIR."""
    scratch = tmp_path / "scratch"
    scratch.mkdir(mode=0o700, exist_ok=True)
    result = subprocess.run(
        [*PYTHON, str(entry), *selector],
        env=dict(os.environ, RV340_SECRET="s3cr3t-demo", TMPDIR=str(scratch)),
        capture_output=True,
        text=True,
        timeout=15,
    )
    _printed(result.stdout)
    return result, json.loads(result.stdout)


def test_read_ignores_an_inherited_tmpdir(tmp_path):
    """Bug: a TMPDIR leaked from another session puts this field's read result in its folder."""
    supervisor = (
        'def main(argv, files):\n    print(\'{"result":"SYNTHETIC_PASS"}\')\n    return 0\n'
    )
    result, summary = _read(_stub(tmp_path, "jira-read", supervisor), tmp_path, "--issue", "T-7")
    folder = Path(summary["result_file"]).parent
    assert result.returncode == 0 and summary["result"] == "SYNTHETIC_PASS"
    assert list((tmp_path / "scratch").iterdir()) == []
    assert folder.parent == SYSTEM_TEMP and folder.name.startswith("slopmeister-read.")
    assert folder.stat().st_uid == os.getuid() and folder.stat().st_mode & 0o777 == 0o700


def test_read_keeps_selectors_literal_before_credentials(tmp_path):
    """Bug: Task expands an approved literal into an environment secret before provider access."""
    copy_file_owner(action := tmp_path / "jira-read")
    shutil.copytree(SOURCE, action / "service_actions")
    shutil.copyfile(SOURCE / "entry.py", action / "entry.py")
    (action / "service_actions/runtime.py").write_text("def require(**_kwargs): pass\n")
    data = profile() | {"token_file": str(tmp_path / "missing-service.env")}
    (action / "config.json").write_text(json.dumps(data))
    entry = action / "entry.py"

    valid, summary = _read(entry, tmp_path, "--find", "--text", "{{.RV340_SECRET}}")
    assert valid.returncode != 0 and summary["result"] == "LOCAL_CREDENTIAL_NOT_PROVISIONED"
    assert "s3cr3t-demo" not in valid.stdout + valid.stderr
    assert "s3cr3t-demo" not in Path(summary["result_file"]).read_text()
    invalid, summary = _read(entry, tmp_path, "unexpected")
    assert invalid.returncode != 0 and summary["result"] == "ARGUMENTS_NOT_SUPPORTED"


def test_read_refuses_the_write_output_route(tmp_path):
    """Bug: a read keeps a second result path the delivered instructions never name."""
    copy_file_owner(action := tmp_path / "jira-read")
    shutil.copytree(SOURCE, action / "service_actions")
    shutil.copyfile(SOURCE / "entry.py", action / "entry.py")
    (action / "service_actions/runtime.py").write_text("def require(**_kwargs): pass\n")
    (action / "config.json").write_text(json.dumps(profile()))
    target = tmp_path / "chosen.json"
    target.write_bytes(b"")
    target.chmod(0o600)
    result, summary = _read(
        action / "entry.py", tmp_path, "--output", str(target), "--issue", "T-7"
    )
    assert result.returncode != 0 and summary["result"] == "ARGUMENTS_NOT_SUPPORTED"
    assert target.read_bytes() == b""


@pytest.mark.parametrize("unsafe", ["symlink", "permissions", "nonempty", "hardlink"])
def test_write_entry_refuses_unsafe_result_file_before_any_provider(tmp_path, unsafe):
    """Bug: a write overwrites a linked, shared or prior result file."""
    copy_file_owner(action := tmp_path / "jira-write")
    shutil.copytree(SOURCE, action / "service_actions")
    shutil.copyfile(SOURCE / "entry.py", action / "entry.py")
    output = tmp_path / "result.json"
    output.write_bytes(b"CANARY" if unsafe == "nonempty" else b"")
    output.chmod(0o644 if unsafe == "permissions" else 0o600)
    if unsafe in ("symlink", "hardlink"):
        target = tmp_path / "target.json"
        output.rename(target)
        if unsafe == "symlink":
            output.symlink_to(target)
        else:
            os.link(target, output)
    result = subprocess.run(
        [*PYTHON, str(action / "entry.py"), "--output", str(output), "--issue", "TEST-7"],
        capture_output=True,
        text=True,
        timeout=15,
    )
    assert result.returncode != 0
    assert json.loads(result.stdout)["result"] == "OUTPUT_FILE_UNSAFE"
    assert output.read_bytes() == (b"CANARY" if unsafe == "nonempty" else b"")


def test_read_captures_complete_large_result_without_tool_output(tmp_path):
    """Bug: a read truncates a 2 MiB result, leaks it to the tool window or shares its file."""
    entry = _stub(
        tmp_path,
        "jira-read",
        "import sys\n"
        "def main(argv, files):\n"
        '    prefix = b\'{"result":"SYNTHETIC_PASS","data":"\'\n'
        "    suffix = b'\"}\\n'\n"
        "    blob = prefix + b'x' * (2097152 - len(prefix) - len(suffix)) + suffix\n"
        "    sys.stdout.buffer.write(blob)\n"
        "    return 0\n",
    )
    result, summary = _read(entry, tmp_path, "--issue", "TEST-7")
    output = Path(summary["result_file"])
    assert result.returncode == 0 and result.stderr == "" and summary["result"] == "SYNTHETIC_PASS"
    assert len(result.stdout) < 1024 and output.parent.parent == SYSTEM_TEMP
    assert output.stat().st_size == 2097152 and output.stat().st_mode & 0o777 == 0o600
    assert json.loads(output.read_bytes())["result"] == "SYNTHETIC_PASS"


def test_rendered_result_directory_is_admitted_without_a_symlink_parent(tmp_path):
    """Bug: the rendered mktemp command gives Mac writers a result path the entry refuses."""
    instruction = (ROOT / "src/service-actions/instructions.md").read_text()
    commands = re.findall(r"/usr/bin/mktemp -d (/[^`\s]+)", instruction)
    template = commands[0 if sys.platform == "darwin" else -1]
    directory = subprocess.check_output(["/usr/bin/mktemp", "-d", template], text=True).strip()
    pattern = directory + "/result.XXXXXXXX"
    output = Path(subprocess.check_output(["/usr/bin/mktemp", pattern], text=True).strip())
    copy_file_owner(action := tmp_path / "jira-write")
    package = action / "service_actions"
    shutil.copytree(SOURCE, package)
    shutil.copyfile(SOURCE / "entry.py", action / "entry.py")
    (package / "supervisor.py").write_text("def main(*args):\n print('PATH_ADMITTED'); return 0\n")
    try:
        result = subprocess.run(
            [*PYTHON, str(action / "entry.py"), "--output", str(output), "--issue", "TEST-7"],
            capture_output=True,
            text=True,
            timeout=15,
        )
        assert result.returncode == 0, result.stdout + result.stderr
        assert output.read_text() == "PATH_ADMITTED\n"
    finally:
        assert output.read_bytes() in (b"", b"PATH_ADMITTED\n")
        output.unlink()
        Path(directory).rmdir()


@pytest.mark.parametrize(
    "ending,kept",
    [("return 0", True), ("return 1", False), ("raise SystemExit(143)", False)],
)
def test_asc_images_survive_only_a_successful_read(tmp_path, ending, kept):
    """Bug: a failed or cancelled read leaves partial screenshots or an unnamed result behind."""
    record = tmp_path / "files.txt"
    entry = _stub(
        tmp_path,
        "asc-read",
        "import json, os, sys\n"
        "def main(argv, files):\n"
        "    assert os.stat(files).st_mode & 0o777 == 0o700\n"
        f"    open({str(record)!r}, 'w').write(files)\n"
        "    open(os.path.join(files, 'feedback-01-1.png'), 'wb').close()\n"
        "    sys.stdout.write(json.dumps({'result': 'ASC_READ_PASS'}))\n"
        f"    {ending}\n",
    )
    scratch = tmp_path / "scratch"
    scratch.mkdir(mode=0o700)
    result = subprocess.run(
        [*PYTHON, str(entry), "--feedback"],
        env=dict(os.environ, TMPDIR=str(scratch)),
        capture_output=True,
        text=True,
        timeout=15,
    )
    files = Path(record.read_text())
    PRINTED.append(folder := files.parent)
    cancelled = ending.startswith("raise")
    assert (result.returncode == 0) is kept and (result.stdout == "") is cancelled
    assert list(scratch.iterdir()) == [] and folder.parent == SYSTEM_TEMP
    assert folder.exists() is not cancelled
    if not cancelled:
        assert Path(json.loads(result.stdout)["result_file"]).parent == folder
    saved = sorted(path.name for path in files.iterdir()) if files.exists() else None
    assert saved == (["feedback-01-1.png"] if kept else None)
