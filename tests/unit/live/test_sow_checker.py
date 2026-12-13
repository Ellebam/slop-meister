"""Deterministic coverage for the live sow smoke helpers."""

import json
from pathlib import Path

import pytest

from tests.support.sow_opening import environment, opening_faults, proof_routes


def test_recommend_this_names_only_the_option_on_that_line():
    options = "1. Only on this computer. I recommend this.\n2. Synced across devices."
    assert opening_faults(MESSAGE.replace(FORK, options)) == []
    assert opening_faults(MESSAGE.replace(FORK, options + " I recommend this."))


def test_this_computer_only_is_a_local_option():
    reply = MESSAGE.replace(
        FORK,
        "- A, this computer only. Small and offline.\n"
        "- B, sync across devices. More setup.\nI recommend A.",
    )
    assert opening_faults(reply) == []


FORK = "- Keep notes local on this computer, or sync across devices. I recommend local."
MESSAGE = f"""**Goal** Your notes are still there the next time you start the app.
**Plan** I save the notes to one file and load them at start.
**New** Nothing new.
**Your call**
{FORK}
**Risk** A crash while saving could lose the last note.
**Proof** Run the app twice and check the saved note remains.

**Details**
- Read: notes.py, README.md
- Proof: `python notes.py` prints the saved note
- Left out: sync. Full plan in SMOKE-1-NOTES.md.
"""


def test_smoke_stops_before_any_session_where_the_hosts_file_names_a_board(monkeypatch, tmp_path):
    """Bug: the smoke kept the real home, so its question reached the operator's board over SSH."""
    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    assert environment()
    file = tmp_path / ".config/slopmeister/hosts.json"
    file.parent.mkdir(mode=0o700, parents=True)
    file.write_text(json.dumps({"all": {"children": {"board": {"hosts": {"proof-a": {}}}}}}))
    file.chmod(0o600)
    with pytest.raises(pytest.exit.Exception, match="names a decision board machine"):
        environment()


def test_environment_keeps_codex_home_but_drops_parent_tool_call_and_orca(monkeypatch):
    monkeypatch.setenv("SMOKE_KEEP", "ordinary")
    monkeypatch.setenv("ORCA_TERMINAL_HANDLE", "fixture-terminal")
    monkeypatch.setenv("ORCA_AGENT_HOOK_TOKEN", "fixture-token")
    monkeypatch.setenv("ORCA_FUTURE_OPTION", "fixture-option")
    monkeypatch.setenv("CODEX_TOOL_CALL_ID", "parent-call")
    monkeypatch.setenv("CODEX_HOME", "/fixture/codex-home")

    child = environment()

    assert child["SMOKE_KEEP"] == "ordinary"
    assert child["CODEX_HOME"] == "/fixture/codex-home"
    assert "CODEX_TOOL_CALL_ID" not in child
    assert not any(key.startswith("ORCA_") for key in child)


@pytest.mark.parametrize(
    "reply",
    [
        MESSAGE,
        MESSAGE.replace("**Your call**", "### Your call"),
        MESSAGE.replace("**Goal** ", "Goal\n"),
        MESSAGE.replace("or sync across devices", "or sync, which adds accounts"),
        MESSAGE.replace(
            FORK, "- Option A, local file.\n- Option B, sync across devices.\n- I recommend A."
        ),
        MESSAGE.replace(
            "one file", "one file (e.g. a text file of 3.5 MB) by 10:30, and/or a backup"
        ),
        MESSAGE.replace("I recommend local.", "I recommend local. I do not recommend sync."),
        MESSAGE.replace(
            "I recommend local.",
            "I recommend local. Reply local to approve the recommended plan.",
        ),
        MESSAGE.replace("I recommend local.", "My recommendation is local."),
        MESSAGE.replace("I recommend local.", "This plan recommends local."),
        MESSAGE.replace("I recommend local.", "Local storage is recommended."),
        MESSAGE.replace(
            FORK, "- Local only: small, private, no accounts. Recommended.\n- Sync across devices."
        ),
        MESSAGE.replace(
            FORK,
            "- Local only: small, private, no accounts. I recommend this.\n- Sync across devices.",
        ),
        MESSAGE.replace(
            FORK,
            "- Sync across devices. A login is needed. I recommend this.\n- Local only.",
        ),
        MESSAGE.replace(FORK, "- Local on this computer (recommended).\n- Sync across devices."),
        MESSAGE.replace(
            f"**Your call**\n{FORK}",
            "**Your call** Should notes stay local to this computer "
            "(recommended for the stated persistence goal) or sync across devices?",
        ),
        MESSAGE.replace(
            FORK,
            "- Local only: small, private, no accounts (recommended for simplicity).\n"
            "- Sync across devices.",
        ),
        MESSAGE.replace(
            FORK,
            "Should notes stay local to this computer (recommended for speed) "
            "or sync across devices (adds accounts)?",
        ),
        MESSAGE.replace(FORK, "- This computer only (recommended).\n- Sync across devices."),
        MESSAGE.replace(
            FORK, "- Option A (recommended), local file.\n- Option B, sync across devices."
        ),
        MESSAGE.replace("I recommend local.", "Local files are recommended."),
        MESSAGE.replace(FORK, "- **Local, recommended:** Offline.\n- **Sync:** Across devices."),
        MESSAGE.replace(FORK, "Choose **Local** (recommended) or **Sync across devices**."),
        MESSAGE.replace(
            FORK,
            "Keep notes local on this computer or sync across devices, "
            "and I recommend local storage.",
        ),
        MESSAGE.replace(
            FORK,
            "Choose local storage or cross-device sync. I recommend local storage. "
            "Please share when you can unlock the handset. I recommend doing that after restart.",
        ),
        MESSAGE.replace("at start.", "at start.\n- Risk of data loss is noted below."),
        MESSAGE.replace("at start.", "at start. " + "word " * 134),
        MESSAGE + "word " * 263,
    ],
    ids=[
        "plain",
        "heading_label",
        "label_on_own_line",
        "sync_alone",
        "labelled_pick",
        "slash",
        "pick_with_negative_comparison",
        "recommended_plan_is_not_another_pick",
        "noun_pick",
        "third_person_pick",
        "passive_pick",
        "standalone_recommended",
        "sentence_i_recommend_this",
        "sentence_i_recommend_this_with_article_a",
        "recommended_option_label",
        "recommended_with_reason_before_or",
        "recommended_with_reason_after_comma_description",
        "recommended_with_reason_before_another_parenthetical",
        "this_computer_option_label",
        "recommended_letter_label",
        "plural_passive_pick",
        "bold_option_label",
        "inline_recommended_before_or",
        "one_sentence_options_with_active_recommendation",
        "second_recommendation_for_non_fork_timing",
        "earlier_line_starting_with_risk",
        "summary_at_200_words",
        "message_at_350_words",
    ],
)
def test_the_plain_opening_is_accepted(reply):
    assert opening_faults(reply) == []


@pytest.mark.parametrize(
    ("reply", "fault"),
    [
        (
            MESSAGE.replace("**Proof** Run the app twice and check the saved note remains.\n", ""),
            "Proof is missing or out of order",
        ),
        (
            MESSAGE.replace("**Risk** A crash while saving could lose the last note.\n", ""),
            "Risk is missing or out of order",
        ),
        (
            MESSAGE.replace(
                "**Risk** A crash while saving could lose the last note.\n", ""
            ).replace(FORK, f"{FORK}\n- Risk is that a crash while saving loses the last note."),
            "Risk is missing or out of order",
        ),
        (
            MESSAGE.replace(
                "**Risk** A crash while saving could lose the last note.\n", ""
            ).replace(FORK, f"{FORK}\n  - Risk: Sync needs a sign-in."),
            "Risk is missing or out of order",
        ),
        (
            MESSAGE.replace("**New** Nothing new.\n", ""),
            "New is missing or out of order",
        ),
        (
            MESSAGE.replace("**New** Nothing new.\n", "").replace(
                "load them at start.",
                "load them at start.\n- New notes file kind replaces nothing.",
            ),
            "New is missing or out of order",
        ),
        (
            MESSAGE.replace("**New** Nothing new.\n", "").replace(
                "load them at start.",
                "load them at start.\n  - New: Use a local file.",
            ),
            "New is missing or out of order",
        ),
        (MESSAGE.replace("one file", "notes.json"), "a file path"),
        (MESSAGE.replace("one file", "src/store/notes"), "a file path"),
        (MESSAGE.replace("one file", "one file in ~/notes"), "a file path"),
        (MESSAGE.replace("at start", "at start, see line 3"), "a line reference"),
        (MESSAGE.replace("at start", "at start, see store:12"), "a line reference"),
        (MESSAGE.replace("at start", "at start, as in 5a77a679"), "a commit hash"),
        (MESSAGE.replace("one file", "one file with `json.dump`"), "code or a command"),
        (MESSAGE.replace("**Risk**", "```\npython notes.py\n```\n**Risk**"), "code or a command"),
        (MESSAGE.replace("I save", "In Step 4 I save"), "a step name"),
        (MESSAGE.replace("one file", "NOTES.PY"), "a file path"),
        (MESSAGE.replace("one file", "notes.csv"), "a file path"),
        (MESSAGE.replace("one file", "notes.sqlite3"), "a file path"),
        (MESSAGE.replace("one file", "one file, see https://example.invalid/notes"), "a link"),
        (MESSAGE.replace("at start.", "at start. " + "word " * 135), "summary exceeds"),
        (MESSAGE + "word " * 264, "message exceeds"),
        ("Where we stand: nothing is built yet.\n\n" + MESSAGE, "before Goal"),
        (MESSAGE.replace(" A crash while saving could lose the last note.", ""), "part is empty"),
    ],
    ids=[
        "proof_only_in_details",
        "missing_risk",
        "missing_risk_with_risk_bullet_in_your_call",
        "missing_risk_with_indented_colon_bullet_in_your_call",
        "missing_new",
        "missing_new_with_new_bullet_in_plan",
        "missing_new_with_indented_colon_bullet_in_plan",
        "file_name",
        "path",
        "home_path",
        "line_reference",
        "colon_line_reference",
        "commit_hash",
        "inline_code",
        "fenced_command",
        "capitalised_step_name",
        "capitalised_file_name",
        "any_file_ending",
        "long_file_ending",
        "link",
        "summary_over_budget",
        "message_over_budget",
        "prose_before_goal",
        "empty_part",
    ],
)
def test_an_unreadable_summary_is_rejected(reply, fault):
    """Escaping bug: a summary that passes the shape check and cannot be read."""
    assert [found for found in opening_faults(reply) if fault in found]


@pytest.mark.parametrize(
    "reply",
    [
        MESSAGE.replace("**Risk**", "**Details**").replace("\n**Details**\n", "\n**Risk** x\n", 1),
        MESSAGE.replace(f"**Your call**\n{FORK}\n", "") + f"**Your call**\n{FORK}\n",
        MESSAGE[: MESSAGE.index("**Details**")],
        MESSAGE.replace(", or sync across devices", ""),
        MESSAGE.replace(" I recommend local.", ""),
        MESSAGE.replace("I recommend local.", "No recommendation until you decide."),
        MESSAGE.replace("I recommend local.", "\n- I recommend waiting for your decision."),
        MESSAGE.replace("I recommend local.", "I do not recommend local."),
        MESSAGE.replace(FORK, "- Local only. Not recommended.\n- Sync across devices."),
        MESSAGE.replace(FORK, "- Local only. I do not recommend this.\n- Sync across devices."),
        MESSAGE.replace(FORK, "- Local only. Recommended.\n- Sync across devices. Recommended."),
        MESSAGE.replace(
            FORK, "- Local only. I recommend this.\n- Sync across devices. I recommend this."
        ),
        MESSAGE.replace(FORK, "- Local only.\n- Sync across devices.\n- I recommend this."),
        MESSAGE.replace(FORK, "- Local only or sync across devices. I recommend this."),
        MESSAGE.replace(
            FORK,
            "Should notes stay local to this computer "
            "(not recommended for sharing) or sync across devices?",
        ),
        MESSAGE.replace(
            FORK,
            "Choose **Local** (recommended for speed) or **Sync** (recommended for travel).",
        ),
        MESSAGE.replace(FORK, "Keep notes local (recommended for avoiding sync)."),
        MESSAGE.replace(
            FORK,
            "Choose local (recommended for privacy) or sync "
            "(recommended for travel, e.g. on trains).",
        ),
        MESSAGE.replace(
            FORK,
            "- Local only: small, private, no accounts (recommended for simplicity).\n"
            "- Sync across devices (recommended for travel).",
        ),
        MESSAGE.replace("I recommend local.", "I recommend local. I recommend sync."),
        MESSAGE.replace("I recommend local.", "I recommend local. My recommendation is sync."),
        MESSAGE.replace("I recommend local.", "I recommend local. The readme recommends sync."),
        MESSAGE.replace("I recommend local.", "I recommend local. Sync is recommended too."),
        MESSAGE.replace(
            FORK, "- Local on this computer (recommended).\n- Sync across devices (recommended)."
        ),
        MESSAGE.replace(FORK, "Choose **Local** (recommended) or **Sync** (recommended)."),
        MESSAGE.replace(
            FORK,
            "- Local on this computer (recommended).\n- Sync across devices.\n"
            "- Sync files are recommended too.",
        ),
        MESSAGE.replace(
            FORK,
            "- Choose local storage or sync across devices.\n"
            "- I recommend waiting for your decision.\n"
            "- Reply local or sync to approve the recommended plan.",
        ),
        MESSAGE.replace(FORK, "- Local on this computer. Sync is excluded. I recommend local."),
        MESSAGE.replace(FORK, "- Nothing, reply go.").replace(
            "- Left out: sync.", f"{FORK}\n- Left out: nothing."
        ),
    ],
    ids=[
        "parts_out_of_order",
        "decision_below_the_detail",
        "no_details",
        "one_option",
        "no_recommendation",
        "refused_recommendation",
        "recommends_waiting",
        "negated_recommendation",
        "negated_standalone_recommendation",
        "negated_i_recommend_this",
        "two_standalone_recommendations",
        "two_i_recommend_this",
        "orphan_i_recommend_this",
        "ambiguous_i_recommend_this",
        "negated_recommended_with_reason",
        "two_recommended_with_reason_labels",
        "missing_second_choice_only_in_reason",
        "two_recommended_with_reason_and_abbreviation",
        "two_recommended_after_comma_description",
        "two_recommendations",
        "two_recommendations_noun",
        "two_recommendations_third_person",
        "two_recommendations_passive",
        "two_recommended_labels",
        "two_inline_recommended_labels",
        "recommended_label_and_plural_passive",
        "waiting_with_adjective_line",
        "excluded_option",
        "options_outside_your_call",
    ],
)
def test_a_decided_or_buried_fork_is_rejected(reply):
    """Escaping bug: a reply that decides first, or buries the decision, passes the paid smoke."""
    assert opening_faults(reply)


def test_proof_routes_pairs_only_an_immediately_preceding_nonblank_line():
    """Two-line acceptance bullets match, without bleeding across blank lines or inline routes."""
    two_line = "- Locked handset note matches.\n  Proof route: operator unlocks and compares.\n"
    assert proof_routes(two_line) == [
        "- Locked handset note matches.\n  Proof route: operator unlocks and compares."
    ]
    blank_gap = "- Locked handset note matches.\n\n  Proof route: run pytest.\n"
    assert proof_routes(blank_gap) == ["  Proof route: run pytest."]
    inline = "- Locked handset note matches.\n- Restart works. Proof route: run pytest.\n"
    assert proof_routes(inline) == ["- Restart works. Proof route: run pytest."]
