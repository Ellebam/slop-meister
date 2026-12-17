"""The branch range, branch name and pull request text checks of `slopmeister quality`."""

from collections.abc import Callable
import os
from pathlib import Path
import re
import resource
import shutil
import subprocess
import sys

import pytest

from slopmeister.quality import identifiers
from tests.support.repos import git, scratch_repo

ROOT = Path(__file__).resolve().parents[3]
PROBE = "sample-customer"
MIB = 1024**2
# Shell stand-ins for `git cat-file --batch` that stop early yet exit zero.
BROKEN_BATCH = {
    "empty": "cat >/dev/null; exit 0",
    "truncated": '"$REAL" "$@" | head -c 60; exit 0',
}
ADDRESS_LIMIT = pytest.mark.skipif(sys.platform != "linux", reason="only Linux enforces RLIMIT_AS")


def _fixture(tmp_path: Path) -> Path:
    """A public main with a task branch, the pattern file outside the repository."""
    root = scratch_repo(tmp_path / "clone")
    git(root, "update-ref", "refs/remotes/origin/main", "HEAD")
    git(root, "checkout", "-q", "-b", "task")
    patterns = tmp_path / "private-patterns"
    patterns.write_text(re.escape(PROBE) + "\n")
    patterns.chmod(0o600)
    return root


def _commit(root: Path, name: str, text: str, *extra: str, encoding: str = "utf-8") -> str:
    (root / name).write_text(text, encoding=encoding)
    git(root, "add", name)
    git(root, "commit", "-q", *extra)
    return git(root, "rev-parse", "--short", "HEAD").strip()


def _quality(
    root: Path,
    *args: str,
    patterns: bool = True,
    limit: Callable[[], None] | None = None,
    extra: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    env = {key: value for key, value in os.environ.items() if key != "SLOPMEISTER_PRIVATE_PATTERNS"}
    env |= extra or {}
    env["HOME"] = str(root.parent)
    if patterns:
        env["SLOPMEISTER_PRIVATE_PATTERNS"] = str(root.parent / "private-patterns")
    command = [str(ROOT / "bin/slopmeister"), "quality", "--root", str(root), *args]
    return subprocess.run(
        command, capture_output=True, text=True, check=False, env=env, preexec_fn=limit
    )


@pytest.mark.parametrize("where", ("message", "author", "added line"))
def test_range_names_the_commit_that_carries_a_term(tmp_path, where):
    root = _fixture(tmp_path)
    _commit(root, "clean.md", "clean\n", "-m", "Add a clean file")
    assert _quality(root).returncode == 0
    text = f"{PROBE}\n" if where == "added line" else "public\n"
    extra = ["-m", "Add notes", "-m", f"- {PROBE}"] if where == "message" else ["-m", "Add notes"]
    if where == "author":
        extra.append(f"--author={PROBE} <probe@example.invalid>")
    short = _commit(root, "notes.md", text, *extra)
    if where == "added line":
        # The tree check would find the term too, so only the range can name a removed one.
        assert _commit(root, "notes.md", "public\n", "-m", "Remove the term") != short
    result = _quality(root)
    assert result.returncode != 0
    assert result.stdout.splitlines() == [f"commit:{short}: field identifier"]
    assert identifiers._range(root, re.compile(PROBE)) == result.stdout.splitlines()
    assert PROBE not in result.stdout + result.stderr


def test_range_reads_a_removed_note_git_shows_as_binary(tmp_path):
    root = _fixture(tmp_path)
    short = _removed_binary_note(root)
    result = _quality(root)
    assert result.returncode != 0
    assert result.stdout.splitlines() == [f"commit:{short}: field identifier"]
    assert PROBE not in result.stdout + result.stderr


def _start_merge(root: Path, kind: str) -> None:
    if kind != "utf-16":
        _commit(root, ".gitattributes", "notes.md -diff\n", "-m", "Hide notes")
    if kind == "delete-modify":
        _commit(root, "notes.md", "old\n", "-m", "Add notes")
    git(root, "checkout", "-q", "-b", "side")
    if kind == "delete-modify":
        git(root, "rm", "notes.md")
    _commit(root, "side.md", "side\n", "-m", "Work on the side")
    git(root, "checkout", "-q", "task")
    if kind == "delete-modify":
        _commit(root, "notes.md", "updated\n", "-m", "Change notes")
        with pytest.raises(subprocess.CalledProcessError):
            git(root, "merge", "-q", "--no-commit", "side")
    else:
        _commit(root, "task.md", "task\n", "-m", "Work on the task")
        git(root, "merge", "-q", "--no-commit", "side")


@pytest.mark.parametrize("kind", ("utf-16", "new", "delete-modify"))
@pytest.mark.parametrize("kept", (True, False))
def test_range_names_the_merge_that_first_adds_a_binary_blob(tmp_path, kept, kind):
    """A combined diff can put mode lines before the binary marker for hidden text."""
    root = _fixture(tmp_path)
    _start_merge(root, kind)
    encoding = "utf-16" if kind == "utf-16" else "utf-8"
    merge = _commit(root, "notes.md", f"public\n{PROBE}\n", "-m", "Merge notes", encoding=encoding)
    if kind != "utf-16":
        patch = git(root, "show", "--format=", "--cc", "HEAD")
        mode = "new file mode " if kind == "new" else "mode 100644,000000.."
        assert f"\n{mode}" in patch and "\nBinary files " in patch
    if not kept:
        git(root, "rm", "-q", "notes.md")
        git(root, "commit", "-q", "-m", "Remove the notes")
    result = _quality(root)
    assert result.returncode != 0
    assert f"commit:{merge}: field identifier" in result.stdout.splitlines(), result.stderr
    assert "Traceback" not in result.stderr
    assert PROBE not in result.stdout + result.stderr


def _removed_binary_note(root: Path) -> str:
    """Git hides the UTF-16 note as binary, so only its blob has the term."""
    short = _commit(root, "notes.md", f"public\n{PROBE}\n", "-m", "Add notes", encoding="utf-16")
    _commit(root, "notes.md", "public\n", "-m", "Clean the notes")
    return short


def test_git_diagnostics_never_print_the_term(tmp_path):
    """Bug: the object reader let Git's own errors through, and one quotes a path with the term."""
    root = _fixture(tmp_path)
    _removed_binary_note(root)
    (root / ".git/objects/info/alternates").write_text(f"{tmp_path / PROBE / 'objects'}\n")
    result = _quality(root)
    assert PROBE not in result.stdout + result.stderr, result.stderr


@pytest.mark.parametrize("mode", sorted(BROKEN_BATCH))
def test_an_incomplete_object_batch_refuses(tmp_path, mode):
    """Bug: Git that stopped before or partway through its replies exited zero and the range
    passed with the term unread."""
    root = _fixture(tmp_path)
    _removed_binary_note(root)
    shim = tmp_path / "shim"
    shim.mkdir()
    (shim / "git").write_text(
        f"#!/bin/sh\nREAL={shutil.which('git')}\n"
        f'case " $* " in *" cat-file --batch "*) {BROKEN_BATCH[mode]};; esac\n'
        'exec "$REAL" "$@"\n'
    )
    (shim / "git").chmod(0o755)
    result = _quality(root, extra={"PATH": f"{shim}:{os.environ['PATH']}"})
    assert result.returncode != 0
    assert "git cat-file failed" in result.stderr
    assert PROBE not in result.stdout + result.stderr


def test_range_names_the_adding_commit_before_an_earlier_dated_deletion(tmp_path, monkeypatch):
    """Bug: a merged side that removes the note, dated before the commit that adds it, was named
    as the adding commit."""
    root = _fixture(tmp_path)
    monkeypatch.setenv("GIT_COMMITTER_DATE", "2030-01-02T00:00:00")
    adds = _commit(root, "notes.md", f"public\n{PROBE}\n", "-m", "Add notes", encoding="utf-16")
    git(root, "checkout", "-q", "-b", "side")
    monkeypatch.setenv("GIT_COMMITTER_DATE", "2030-01-01T00:00:00")
    git(root, "rm", "-q", "notes.md")
    git(root, "commit", "-q", "-m", "Remove the notes")
    git(root, "checkout", "-q", "task")
    monkeypatch.setenv("GIT_COMMITTER_DATE", "2030-01-03T00:00:00")
    _commit(root, "task.md", "task\n", "-m", "Work on the task")
    git(root, "merge", "-q", "--no-edit", "side")
    result = _quality(root)
    assert result.returncode != 0
    assert result.stdout.splitlines() == [f"commit:{adds}: field identifier"], result.stderr


def test_feed_ignores_git_that_closed_its_input_before_the_flush():
    """Bug: the write stayed buffered, so the broken pipe was raised on close outside the
    suppression and the feeder thread printed a traceback."""
    read, write = os.pipe()
    os.close(read)
    identifiers._feed(os.fdopen(write, "wb"), b"objects\n")


def _limited(megabytes: int):
    size = megabytes * MIB
    return lambda: resource.setrlimit(resource.RLIMIT_AS, (size, size))


def _binary_files(root: Path, sizes: tuple[int, ...]) -> None:
    """Distinct binary files the branch adds and removes again, so only the range reads them."""
    names = [f"asset-{n}.bin" for n in range(len(sizes))]
    for n, (name, size) in enumerate(zip(names, sizes, strict=True)):
        with (root / name).open("wb") as stream:
            stream.write(bytes([n + 1]))
            stream.truncate(size * MIB)
    git(root, "add", *names)
    git(root, "commit", "-q", "-m", "Add assets")
    git(root, "rm", "-q", *names)
    git(root, "commit", "-q", "-m", "Remove assets")


@ADDRESS_LIMIT
def test_range_reads_binary_blobs_one_at_a_time(tmp_path):
    """Bug: the check held every object of the range at once, so a clean branch with a few large
    files crashed where each file alone fits."""
    root = _fixture(tmp_path)
    _binary_files(root, (30, 30, 30, 30))
    result = _quality(root, limit=_limited(192))
    assert result.returncode == 0, result.stderr


@ADDRESS_LIMIT
def test_range_refuses_one_object_beyond_memory_without_a_traceback(tmp_path):
    root = _fixture(tmp_path)
    # Ordinary binary data needs no decoded copy. A BOM-marked note still does.
    with (root / "note.txt").open("wb") as stream:
        stream.write("public".encode("utf-16"))
        stream.truncate(80 * MIB)
    git(root, "add", "note.txt")
    git(root, "commit", "-qm", "Add large note")
    git(root, "rm", "-q", "note.txt")
    git(root, "commit", "-qm", "Remove large note")
    result = _quality(root, limit=_limited(128))
    assert result.returncode != 0
    assert "cannot read one Git object in the available memory" in result.stderr
    assert "Traceback" not in result.stderr


def test_term_the_branch_removes_from_main_is_no_finding(tmp_path):
    root = _fixture(tmp_path)
    git(root, "checkout", "-q", "main")
    _commit(root, "old.md", f"{PROBE}\n", "-m", "Add an old file")
    git(root, "update-ref", "refs/remotes/origin/main", "HEAD")
    git(root, "checkout", "-q", "-B", "task")
    _commit(root, "old.md", "public\n", "-m", "Clean the old file")
    result = _quality(root)
    assert result.returncode == 0, result.stdout


def test_branch_name_and_pull_request_text_are_named_without_the_term(tmp_path):
    root = _fixture(tmp_path)
    git(root, "checkout", "-q", "-b", f"fix-{PROBE}")
    body = tmp_path / "body.md"
    body.write_text(f"Title\n\nFixes {PROBE}.\n")
    result = _quality(root, "--pr-text", str(body))
    assert result.returncode != 0
    assert result.stdout.splitlines() == ["branch: field identifier", "pr-text:3: field identifier"]
    assert PROBE not in result.stdout + result.stderr


def test_range_fails_closed_without_origin_main(tmp_path):
    root = _fixture(tmp_path)
    git(root, "update-ref", "-d", "refs/remotes/origin/main")
    result = _quality(root)
    assert result.returncode != 0 and "needs origin/main" in result.stderr
    assert "Traceback" not in result.stderr


@pytest.mark.parametrize("kind", ("missing", "directory", "no patterns", "unreadable"))
def test_unusable_pull_request_text_fails_closed(tmp_path, kind):
    if kind == "unreadable" and os.geteuid() == 0:
        pytest.skip("root reads a file without read permission")
    root = _fixture(tmp_path)
    body = tmp_path / "body.md"
    if kind == "directory":
        body.mkdir()
    elif kind in ("no patterns", "unreadable"):
        body.write_text(f"{PROBE}\n")
    if kind == "unreadable":
        body.chmod(0o000)
    result = _quality(root, "--pr-text", str(body), patterns=kind != "no patterns")
    assert result.returncode != 0 and "pull request text" in result.stderr
    assert PROBE not in result.stdout + result.stderr
    assert "Traceback" not in result.stderr


def test_binary_contents_pass_but_paths_and_disguised_text_still_refuse(tmp_path, monkeypatch):
    root = _fixture(tmp_path)
    monkeypatch.setenv(identifiers.PATTERN_VARIABLE, str(tmp_path / "private-patterns"))
    (root / ".gitattributes").write_text("*.gif diff\n*.gz -diff\n")
    for name, prefix in (("clip.gif", b"GIF89a\x01\0"), ("page.gz", b"\x1f\x8b\x08\0")):
        (root / name).write_bytes(prefix + PROBE.encode())
    git(root, "add", "clip.gif", "page.gz", ".gitattributes")
    git(root, "commit", "-qm", "Add media")
    assert identifiers.findings(root) == []

    (root / f"{PROBE}.gif").write_bytes(b"GIF89a\x01\0")
    short = _commit(root, "note.gz", PROBE, "-m", "Add text")
    blocked = _quality(root)
    assert blocked.returncode != 0
    assert "committable path #" in blocked.stdout
    assert "note.gz:1: field identifier" in blocked.stdout
    assert f"commit:{short}: field identifier" in blocked.stdout
    assert PROBE not in blocked.stdout + blocked.stderr


def test_compact_js_symbols_pass_but_text_and_other_source_still_refuse(tmp_path, monkeypatch):
    root = _fixture(tmp_path)
    monkeypatch.setenv(identifiers.PATTERN_VARIABLE, str(tmp_path / "private-patterns"))
    (tmp_path / "private-patterns").write_text(r"\bxyz\b|\.x\.yz\b")
    padding = "a=0;" * 300
    compact = padding + "let x=0,xyz=2;function f(){return this.x.yz(xyz)}"
    code = [
        compact,
        padding + 'if(a){b()}/"/g.test(s);f(xyz);',
        padding + 'x/2/3;log("ratio");f(xyz);',
    ]
    _commit(root, "bundle.js", "\n".join(code) + "\n", "-m", "Add bundle")
    assert identifiers.findings(root) == []

    text = "\n".join([compact, padding + 'log("one,xyz,two");', "/*", compact, "*/", "let xyz=1;"])
    short = _commit(root, "text.mjs", text, "-m", "Add literals")
    assert identifiers.findings(root) == [
        *(f"text.mjs:{number}: field identifier" for number in (1, 2, 4, 6)),
        f"commit:{short}: field identifier",
    ]
    _commit(root, "text.mjs", "public", "-m", "Remove literals")
    (root / "plain.txt").write_text(compact)
    blocked = _quality(root)
    assert blocked.returncode != 0
    assert blocked.stdout.splitlines() == [
        "plain.txt:1: field identifier",
        f"commit:{short}: field identifier",
    ]
    assert "xyz" not in blocked.stdout + blocked.stderr


@pytest.mark.parametrize(
    "statement",
    [
        "log(`one,xyz,two`);",
        "/* one,xyz,two */",
        'if(a)/"/g.test(x);log("one,xyz,two");',
        'function f(){}/"/g.test(x);log("one,xyz,two");',
        'i++/2;log("one/two,xyz,three");',
        'x.in/2;log("one/two,xyz,three");',
        'class A{#in=4;f(){return this.#in/2+log("one/two,xyz,three")}}',
        'p.catch(f)/2;log("one/two,xyz,three");',
        "s=`a ${x.in/2} one/two,xyz,three`;",
        'const of=12;of/2;log("one/two,xyz,three");',
        'const statement=12;statement/2;log("one/two,xyz,three");',
        "s=`a ${statement/2} one/two,xyz,three`;",
        'var yield=12;yield/2;log("one/two,xyz,three");',
        'var await=12;await/2;log("one/two,xyz,three");',
        "s=`a ${of/2} one/two,xyz,three`;",
        'import x from "y"\n/"/g.test(x);log("one,xyz,two");',
        'export default /"/g;log("one,xyz,two");',
        'for await(const x of y)/"/g.test(x);log("one,xyz,two");',
        'async function f(s){return [...await /"/g.exec(s)]}log("one,xyz,two");',
        'function* f(s){return [...yield /"/g.exec(s)]}log("one,xyz,two");',
        'const a=[...typeof /"/g];log("one,xyz,two");',
        'x/ /"/g.test(s);log("one,xyz,two");',
        'x instanceof /"/g.constructor;log("one,xyz,two");',
        'new /"/g.constructor();log("one,xyz,two");',
        'class A extends /"/.constructor{}log("one,xyz,two");',
        'function f(){}/"/g.test(x);y={a:1}/2;log("one/two,xyz,three");',
    ],
)
def test_compact_javascript_keeps_literal_and_comment_text(tmp_path, monkeypatch, statement):
    root = _fixture(tmp_path)
    monkeypatch.setenv(identifiers.PATTERN_VARIABLE, str(tmp_path / "private-patterns"))
    (tmp_path / "private-patterns").write_text(r"\bxyz\b")
    text = statement + "a=0;" * 300 + "\n"
    short = _commit(root, "bundle.js", text, "-m", "Add bundle")
    line = len(statement.splitlines())
    assert identifiers.findings(root) == [
        f"bundle.js:{line}: field identifier",
        f"commit:{short}: field identifier",
    ]


def test_unchanged_compact_symbols_in_git_hunk_headers_are_not_additions(tmp_path, monkeypatch):
    root = _fixture(tmp_path)
    monkeypatch.setenv(identifiers.PATTERN_VARIABLE, str(tmp_path / "private-patterns"))
    (tmp_path / "private-patterns").write_text(r"\bxyz\b")
    symbol = "var q=function(xyz,b){return b};" + "a=0;" * 300
    for value in (1, 2):
        text = f"{symbol}\na={value};\n{symbol}\nb={value};\n"
        _commit(root, "bundle.js", text, "-m", "Update bundle")
    patch = git(root, "show", "-U0", "--format=", "HEAD")
    assert sum(line.startswith("@@") and "xyz" in line for line in patch.splitlines()) == 2
    assert identifiers.findings(root) == []

    # The first line below a header can be a genuine addition, even if later removed.
    added = _commit(root, "bundle.js", 'log("xyz");\n' + text, "-m", "Insert a literal")
    _commit(root, "bundle.js", text, "-m", "Remove the literal")
    assert identifiers.findings(root) == [f"commit:{added}: field identifier"]
