"""Per-machine prerequisites a fresh Mac misses. Each names the bug that escapes without it."""

from pathlib import Path
import shutil

import pytest

from slopmeister.workstation import prerequisites

KEY = "0123456789ABCDEF"
OTHER = "FEDCBA9876543210"
HOME = Path("/nonexistent-home")


@pytest.fixture
def machine(monkeypatch):
    """Answers keyed by command line, an unlisted git key is unset and anything else exits 1."""
    answers: dict[tuple[str, ...], tuple[int | None, str]] = {}

    def run(*argv: str) -> tuple[int | None, str]:
        return answers.get(argv, (1, ""))

    monkeypatch.setattr(prerequisites.host, "run", run)
    return answers


def config(answers, **settings):
    for key, value in settings.items():
        answers[("git", "config", "--global", "--get", key.replace("_", "."))] = (0, value)


def test_signing_is_ok_with_an_imported_openpgp_key(machine):
    config(machine, commit_gpgsign="true", user_signingkey=KEY)
    machine[("gpg", "--list-secret-keys", KEY)] = (0, f"sec {KEY}")
    found = prerequisites.git_signing(HOME)
    assert (found.name, found.status) == ("git:signing", "ok")
    assert KEY not in found.evidence


@pytest.mark.parametrize(
    "settings,evidence",
    [
        ({"user_signingkey": KEY}, "commit.gpgsign is not true"),
        ({"commit_gpgsign": "true"}, "user.signingkey is unset"),
        ({"commit_gpgsign": "true", "user_signingkey": OTHER}, "gpg holds no secret key"),
    ],
)
def test_signing_without_a_usable_key_is_a_problem_that_names_the_checklist(
    machine, settings, evidence
):
    """Bug: a fresh Mac commits unsigned or fails at the first commit with no hint why."""
    config(machine, **settings)
    found = prerequisites.git_signing(HOME)
    assert found.status == "problem" and evidence in found.evidence
    assert "commit.gpgsign" in found.fix
    assert OTHER not in found.evidence + found.fix


def test_signing_nobody_set_up_is_optional(machine):
    """Bug: a fresh machine with no signing reported a problem for an optional part."""
    found = prerequisites.git_signing(HOME)
    assert found.status == "ok" and prerequisites.NOT_SET_UP in found.evidence


def test_signing_is_unknown_when_git_cannot_answer(machine, monkeypatch):
    monkeypatch.setattr(prerequisites.host, "run", lambda *argv: (None, "git could not run"))
    assert prerequisites.git_signing(HOME).status == "unknown"


def test_identity_names_each_unset_key(machine):
    config(machine, user_name="Someone")
    found = prerequisites.git_identity()
    assert (found.status, found.evidence) == ("problem", "unset: user.email")
    assert "Someone" not in found.evidence


def test_an_empty_identity_value_counts_as_unset(machine):
    """Bug: git config exits 0 for an empty user.email, the doctor says ok and Git refuses."""
    config(machine, user_name="Someone", user_email="")
    assert prerequisites.git_identity().evidence == "unset: user.email"


def ssh(machine, key, **fingerprints):
    """Private key files at mode 600 with their fingerprints, as ssh-keygen -l prints them."""
    config(machine, commit_gpgsign="true", user_signingkey=str(key), gpg_format="ssh")
    for name, fingerprint in fingerprints.items():
        path = key.parent / name.replace("_", ".")
        path.write_text("key")
        path.chmod(0o600)
        machine[("ssh-keygen", "-l", "-f", str(path))] = (0, f"256 {fingerprint} c (ED25519)")


@pytest.mark.parametrize("held", [True, False])
def test_ssh_signing_needs_a_private_signer_not_only_a_public_key(machine, tmp_path, held):
    """Bug: a public key alone reads ok, then Git cannot sign the first commit."""
    public = tmp_path / "signing.pub"
    ssh(machine, public, signing_pub="SHA256:PUBLIC")
    machine[("ssh-add", "-l")] = (0, "256 SHA256:PUBLIC agent (ED25519)" if held else "")
    found = prerequisites.git_signing(HOME)
    assert found.status == ("ok" if held else "problem")
    assert "SHA256" not in found.evidence and str(public) not in found.evidence
    machine[("ssh-add", "-l")] = (1, "")
    ssh(machine, public, signing="SHA256:PUBLIC")
    assert prerequisites.git_signing(HOME).status == "ok"


def test_ssh_signing_rejects_a_sibling_that_is_not_the_same_key(machine, tmp_path):
    """Bug: any file beside the .pub reads ok while Git cannot sign with it."""
    ssh(machine, tmp_path / "signing.pub", signing_pub="SHA256:PUBLIC", signing="SHA256:OTHER")
    assert prerequisites.git_signing(HOME).status == "problem"


def test_ssh_signing_accepts_a_private_key_path_only_when_it_is_closed(machine, tmp_path):
    """Bug: a private key named directly reads as a missing signer although Git signs with it,
    or a key others can read reads ok although ssh-keygen ignores it and Git cannot sign."""
    ssh(machine, tmp_path / "signing", signing="SHA256:PUBLIC")
    assert prerequisites.git_signing(HOME).status == "ok"
    (tmp_path / "signing").chmod(0o644)
    assert prerequisites.git_signing(HOME).status == "problem"


def test_ssh_signing_never_reads_a_key_in_the_token_folder(machine, tmp_path, monkeypatch):
    """Bug: a signing key path into the token folder makes the doctor read a 1Password token."""
    calls, answer = [], prerequisites.host.run
    monkeypatch.setattr(
        prerequisites.host, "run", lambda *argv: calls.append(argv) or answer(*argv)
    )
    folder = tmp_path / prerequisites.secret_tier.DIRECTORY
    folder.mkdir(parents=True)
    (folder / "tier-one.token").write_text("token")
    (tmp_path / "link.pub").symlink_to(folder / "tier-one.token")
    for key in (folder / "tier-one.token", tmp_path / "link.pub"):
        ssh(machine, key)
        found = prerequisites.git_signing(tmp_path)
        assert (found.status, found.evidence) == (
            "problem",
            f"user.signingkey points into ~/{prerequisites.secret_tier.DIRECTORY}",
        )
    assert calls and not [argv for argv in calls if argv[0] != "git"]


def tokens(home):
    folder = home / prerequisites.secret_tier.DIRECTORY
    folder.mkdir(parents=True)
    folder.chmod(0o700)
    for name in (*prerequisites.OP_FILES, prerequisites.secret_approval.SETTINGS):
        (folder / name).write_text("value\n")
        (folder / name).chmod(0o600)
    return folder


def test_private_token_files_are_ok_without_being_opened(tmp_path, monkeypatch):
    """Bug: the doctor reads a token the global rules forbid agents to read."""
    tokens(tmp_path)

    def refuse(*args, **kwargs):
        raise AssertionError("a token file was opened")

    with monkeypatch.context() as patch:
        patch.setattr("builtins.open", refuse)
        patch.setattr(prerequisites.os, "open", refuse)
        patch.setattr("io.open", refuse)
        found = prerequisites.op_tokens(tmp_path)
    assert found.status == "ok"


def relink(token):
    token.unlink()
    (token.parents[3] / "elsewhere").write_text("value\n")
    token.symlink_to(token.parents[3] / "elsewhere")


BREAKAGES = {
    "mode": lambda token: token.chmod(0o644),
    "symlink": relink,
    "link": lambda token: (token.parents[3] / "second").hardlink_to(token),
    "empty": lambda token: token.write_text(""),
    "folder": lambda token: token.parent.chmod(0o755),
}


@pytest.mark.parametrize("breakage", sorted(BREAKAGES))
def test_a_token_the_broker_refuses_is_a_problem(tmp_path, breakage):
    """Bug: the doctor reads ok and the first secret request then fails."""
    token = tokens(tmp_path) / "tier-one.token"
    BREAKAGES[breakage](token)
    found = prerequisites.op_tokens(tmp_path)
    assert found.status == "problem" and "task op:setup" in found.fix
    assert "value" not in found.evidence
    expected = "mode 700" if breakage == "folder" else "tier-one.token"
    assert found.evidence.endswith(expected)


@pytest.fixture
def browser(tmp_path, monkeypatch):
    """Chrome, the page tool and one agent profile that Chrome has opened."""
    chrome, entry, profile = tmp_path / "chrome", tmp_path / "cli.js", tmp_path / "browsers/plot"
    for folder in (profile.parent, profile):
        folder.mkdir(mode=0o700)
    for file in (chrome, entry, profile / "Local State"):
        file.touch()
    state = prerequisites.browser_state
    monkeypatch.setattr(state, "CHROME", {prerequisites.paths.platform(): chrome})
    monkeypatch.setattr(state, "PROFILES", profile.parent)
    monkeypatch.setattr(state, "data_home", lambda: tmp_path)
    monkeypatch.setattr(state, "PAGE_CLI", entry.name)
    return tmp_path


def test_a_ready_agent_browser_is_ok(browser):
    ready = "Chrome, the page tool and a profile are ready"
    result = prerequisites.Result("agent-browser", "ok", ready, "none")
    assert prerequisites.agent_browser() == result
    # One ready profile is enough, whatever state another one is in.
    (browser / "browsers/another").mkdir(mode=0o755)
    assert prerequisites.agent_browser() == result


def test_a_failed_start_without_the_page_tool_names_both_fixes(browser):
    """Bug: a profile folder Chrome never opened reads as an optional part nobody chose."""
    (browser / "cli.js").unlink()
    (browser / "browsers/plot/Local State").unlink()
    found = prerequisites.agent_browser()
    assert (found.name, found.status) == ("agent-browser", "problem")
    assert found.evidence == (
        f"no page tool at {browser}/cli.js; no profile that Chrome has opened in {browser}/browsers"
    )
    assert found.fix == f"{prerequisites.PAGE_TOOL_FIX}; {prerequisites.PROFILE_FIX}"


@pytest.mark.parametrize(
    ("breakage", "fix"),
    [
        (lambda root: (root / "chrome").unlink(), "install Google Chrome"),
        (lambda root: (root / "cli.js").unlink(), "run task browser:install"),
        (lambda root: shutil.rmtree(root / "browsers"), "open the first"),
        # `start` makes the folder before Chrome opens, so a failed start leaves one behind.
        (lambda root: (root / "browsers/plot/Local State").unlink(), "open the first"),
        # `start` refuses this name, so the backup helps no agent.
        (
            lambda root: (root / "browsers/plot").rename(root / "browsers/plot.bak"),
            "open the first",
        ),
    ],
    ids=["chrome", "page-tool", "profile", "never-opened", "backup"],
)
def test_agent_browser_names_only_the_fix_of_the_missing_part(browser, breakage, fix):
    breakage(browser)
    found = prerequisites.agent_browser()
    assert found.status == "problem"
    assert found.fix.startswith(fix) and ";" not in found.fix + found.evidence


@pytest.mark.parametrize(("folder", "mode"), [("browsers/plot", 0o755), ("browsers", 0o750)])
def test_a_browser_folder_open_to_others_names_the_repair_that_works(browser, folder, mode):
    """Bug: the doctor says to open a browser, and `start` then refuses the same folder."""
    exposed = browser / folder
    exposed.chmod(mode)
    with pytest.raises(ValueError, match="BROWSER_PROFILE_REFUSED"):
        prerequisites.browser_state.private(exposed)
    found = prerequisites.agent_browser()
    assert found.status == "problem" and ";" not in found.fix + found.evidence
    assert found.fix.endswith(
        f"check {exposed}, replace it if it is a link, and run chmod 700 on it"
    )
    exposed.chmod(0o700)
    assert prerequisites.agent_browser().status == "ok"


@pytest.mark.parametrize("name", ["browsers", "browsers/plot"])
@pytest.mark.parametrize("installed", [False, True])
def test_a_dangling_link_needs_repair_even_without_the_page_tool(browser, name, installed):
    if not installed:
        (browser / "cli.js").unlink()
    link = browser / name
    shutil.rmtree(link)
    link.symlink_to(browser / "missing")
    result = prerequisites.agent_browser()
    assert result.status == "problem" and f"check {link}, replace it" in result.fix


def test_a_linked_profile_is_a_problem_that_names_the_link(browser):
    """Bug: chmod alone changes the target, and `start` still refuses the link."""
    profile = browser / "browsers/plot"
    profile.rename(browser / "real")
    profile.symlink_to(browser / "real")
    found = prerequisites.agent_browser()
    assert found.status == "problem" and f"check {profile}, replace it if it is a link" in found.fix


def test_missing_browser_meter_and_tokens_are_optional(browser, tmp_path):
    """Bug: a fresh machine reported optional parts nobody chose as problems or ok."""
    (browser / "cli.js").unlink()
    shutil.rmtree(browser / "browsers/plot")
    (browser / "browsers/.DS_Store").touch()
    for found in (
        prerequisites.agent_browser(),
        prerequisites.context_meter(tmp_path),
    ):
        assert found.status == "optional" and "off:" in found.evidence
        assert found.fix.startswith("optional;")
    tokens = prerequisites.op_tokens(tmp_path)
    assert (tokens.status, tokens.fix) == ("ok", "none")
    assert tokens.evidence.endswith(prerequisites.NOT_SET_UP)
    # Orca on Linux keeps plugins under ~/.config, where the reader must be found too.
    for folder in ("Library/Application Support/orca/plugins", ".config/orca/plugins"):
        reader = tmp_path / folder / prerequisites.meter.PLUGIN / "1.0.0/src/reader.mjs"
        reader.parent.mkdir(parents=True)
        assert prerequisites.context_meter(tmp_path).status == "problem"
        reader.touch()
        present = prerequisites.context_meter(tmp_path)
        assert present.status == "ok"
        assert "automatic compaction-count redispatch available" in present.evidence
        assert prerequisites.meter.reader(tmp_path) == reader
        shutil.rmtree(tmp_path / folder / prerequisites.meter.PLUGIN)


def test_context_meter_reports_problem_when_reader_exists_without_node(tmp_path, monkeypatch):
    """Bug: doctor claimed automatic compaction-count redispatch worked when node was off PATH."""
    reader = tmp_path / ".config/orca/plugins" / prerequisites.meter.PLUGIN / "1.0.0/src/reader.mjs"
    reader.parent.mkdir(parents=True)
    reader.touch()
    monkeypatch.setattr(
        prerequisites.shutil, "which", lambda name: None if name == "node" else "/bin/x"
    )
    found = prerequisites.context_meter(tmp_path)
    assert found.status == "problem"
    assert "node is not on PATH" in found.evidence
    assert "manual --redispatch works" in found.evidence
    assert "node" in found.fix.lower()


def test_linux_reports_the_meter_without_the_mac_power_row(tmp_path, monkeypatch):
    monkeypatch.setattr(prerequisites.paths, "platform", lambda: "linux")
    ok = prerequisites.Result("stub", "ok", "", "none")
    for name in (
        "git_identity",
        "git_signing",
        "op_tokens",
        "agent_browser",
        "session_permissions",
    ):
        monkeypatch.setattr(prerequisites, name, lambda *_: ok)
    found = [row.name for row in prerequisites.rows(tmp_path)]
    assert "context-meter" in found and "power:sleep" not in found


CUSTOM = "Battery Power:\n sleep                1\nAC Power:\n sleep                {}\n womp 1\n"


@pytest.mark.parametrize(
    "answer,status",
    [((0, CUSTOM.format(0)), "ok"), ((0, CUSTOM.format(1)), "problem"), ((1, ""), "unknown")],
)
def test_sleep_on_ac_power_is_read_from_its_own_section(machine, answer, status):
    """Bug: the battery value passes for the mains value, or a failed read passes as ok."""
    machine[("pmset", "-g", "custom")] = answer
    assert prerequisites.power_sleep().status == status


@pytest.mark.parametrize("fix", ["OP_FIX", "CHROME_FIX", "PROFILE_FIX"])
def test_a_fix_names_a_setup_section_the_repository_has(fix):
    """Bug: the doctor sent a fresh machine to a setup page the repository does not have."""
    page, anchor = getattr(prerequisites, fix).rsplit("see ", 1)[1].split("#")
    text = (Path(__file__).resolve().parents[3] / page).read_text()
    assert f"# {anchor.replace('-', ' ').capitalize()}\n" in text
