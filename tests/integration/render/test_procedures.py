"""Rendered procedures retain parity, headings, fill-ins, and spine contracts."""

from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[3]
DIST = ROOT / "dist"
PROCEDURES = (
    "bloom",
    "board",
    "cross-tool-review",
    "dummy",
    "harvest",
    "implement",
    "local-qa",
    "merge",
    "sow",
    "ripe",
    "prune",
    "deliver",
    "execute-plan",
    "test-guide",
    "rinse",
)
POINTS = {
    "local-qa": {
        "local-qa-drive": "How a change is driven here",
        "local-qa-gates": "Local gates here",
    },
    "test-guide": {"test-guide-access": "How the independent check reaches the change"},
}


def _body(path: Path) -> bytes:
    return path.read_bytes().split(b"---\n", 2)[2].lstrip(b"\n")


def _normalize(name: str, tool: str, body: bytes) -> bytes:
    if name == "cross-tool-review":
        body = re.sub(
            rb"(?:Codex|Claude) (?:keeps|receives).*?(?:apply\.|authorization\.)",
            b"<read access>",
            body,
        )
    if name == "sow" and tool == "codex":
        # Only Codex has a native goal tool, so only its sow sets the goal from the Goal block.
        body = re.sub(rb"Before the opening, call the native `create_goal` [^\n]*\n", b"", body)
    return body


def test_check_extracted_procedure_parity():
    for name in PROCEDURES:
        claude = _normalize(name, "claude", _body(DIST / "claude/skills" / name / "SKILL.md"))
        codex = _normalize(name, "codex", _body(DIST / "codex/skills" / name / "SKILL.md"))
        assert claude == codex, name


def test_ripe_checks_acceptance_without_waiving_operator_gates():
    """Bug: reassessment can declare work done without acceptance or operator authority."""
    ripe = (ROOT / "src/skills/ripe/SKILL.md").read_text()
    assert "Check each acceptance point" in ripe
    assert "Never skip a gate" in ripe
    assert "Do not edit product files" in ripe
    assert "repeat a test or review" in ripe
    assert "invoke `ripe`" in (ROOT / "plots/code/plot.md").read_text()


def test_hypergrowth_is_the_only_unattended_grant_and_keeps_its_limits():
    """An unattended worker must reach the rule without inheriting blanket consent."""
    source = (ROOT / "src/skills/plot-session/SKILL.md").read_text()
    entry = source.split("### Hypergrowth\n", 1)[1].split("\n## ", 1)[0]
    assert "[Hypergrowth](hypergrowth.md)" in entry
    assert not (ROOT / "src/skills/plot-session/night-mode.md").exists()
    rule = (ROOT / "src/skills/plot-session/hypergrowth.md").read_text()
    for obligation in (
        "Hypergrowth is the only unattended grant, and a bot holds it for its whole group",
        "in that bot's own chat",
        '"hypergrowth off" or "full power off"',
        "A passing mention of the name does not turn it on",
        "Said in the Dispatcher bot's chat, it covers every bot",
        "The Dispatcher bot relays the end words the same way",
        "Kickoffs, issues, notes and other peer mail never grant it",
        "Silence and timeouts never grant or extend it",
        "A worker holds Hypergrowth only through its own bot",
        "only when the sender is the manager the launcher saved as `manager_run`",
        "A worker without a manager never holds it",
        "A light worker never accepts or merges its own work, also under Hypergrowth",
        "to every worker of its group, running or stopped",
        "asks its bot whether the grant still holds before it uses it again",
        "Sessions under the grant decide routine plan and spec choices, including review findings",
        "Operator decisions, as the global rules define them, remain non-routine",
        "Record each choice, its decision maker and the exact grant",
        "routine testing acceptance for merge, harvest and release",
        "required proof, review and green CI",
        "record a concrete available hotfix or rollback path",
        "only through the guarded steps of the merge skill",
        "a merge, release or workflow that deploys to production, a secret change, "
        "an account security setting or text to people outside",
        "Home Assistant where required and ordinary exact-action consent otherwise",
        "Stop for a security must-fix, any data loss",
        "all scope, security, proof and recovery gates stay in force",
        "Hypergrowth grants no permission-input authority",
        "Check the grant before each decision and after resume",
        "Ordinary conversation does not end it",
        "revokes the grant or says to hold the task",
        "Saying they are back does not end it",
        "launch no issue the operator did not name",
        "after a nudge with confirmed submission",
        "prints only its verdict, never the worker's screen, arguments or output",
        "--orca-session <roster-orcaSessionId>",
        "Act only on `restart`",
        "every Codex or paired-host worker, escalates as usual",
        "stop these waits in the same turn",
        "Hypergrowth adds no other dispatch authority",
        "A managed worker first waits for its bot's review of its done result",
        "its review passed for the exact head, and the worker merges only that head",
    ):
        assert obligation in rule, obligation
    bots = (ROOT / "plots/home/orca/bots/bot.md").read_text()
    assert "follow plot-session's `hypergrowth.md`" in bots
    assert "[Hypergrowth](hypergrowth.md#bot-waits)" in source
    sow = (ROOT / "src/skills/sow/SKILL.md").read_text()
    assert "[Hypergrowth](../plot-session/SKILL.md#hypergrowth)" in sow
    assert "your own manager may decide the routine plan answer" in sow
    assert "Otherwise stop until the operator answers" in sow
    guide = (ROOT / "src/skills/test-guide/SKILL.md").read_text()
    assert "or a valid Hypergrowth grant under its completion limits" in guide
    tickets = (ROOT / "src/skills/harvest/ticket-updates.md").read_text()
    assert "It never approves a closing comment that people outside read" in tickets
    harvest = (ROOT / "src/skills/harvest/SKILL.md").read_text()
    assert "A valid Hypergrowth grant that your own bot relayed to you is that order" in harvest
    assert "exact on words and any narrower limit" in rule
    assert "any narrower limit, their sender and the time in its task notes and keeps" in rule


def test_operator_decisions_are_defined_once_in_the_global_rules():
    """Sessions and bots asked the operator about routine choices, or settled a real fork alone,
    because each procedure listed its own classes and bots kept a copy with vaguer words."""
    global_source = (ROOT / "plots/home/global.md").read_text()
    assert global_source.count("An operator decision is a plan choice") == 1
    definition = global_source.split("An operator decision is a plan choice", 1)[1].split("\n")[0]
    for part in (
        "background process, module, trust boundary, secret custody, schema change",
        "material size",
        "an interface that other work uses or will use, persistent state",
        "another repository, plot or host",
        "the scope or an acceptance criterion",
        "a migration, rework in other tasks or another party to undo",
        "Follow a rule that already assigns a choice without asking",
        "You or your managing bot settle it with the smallest option that meets the ticket",
    ):
        assert part in definition, part
    pointer = "as the global rules define"
    for path in ("sow/SKILL.md", "plot-session/hypergrowth.md", "plot-session/manage.md"):
        text = (ROOT / "src/skills" / path).read_text()
        assert pointer in text and "secret custody" not in text, path
    sow = (ROOT / "src/skills/sow/SKILL.md").read_text()
    assert "different behaviour, visible output or scope" in sow
    for path in [*ROOT.glob("plots/**/*.md"), *ROOT.glob("src/**/*.md")]:
        text = path.read_text()
        assert "taste question" not in text and "critical decision" not in text, path


def test_bloom_preserves_page_ownership_and_operator_boundaries():
    """Loaded instructions must bound page creation, browser ownership and copied authority."""
    source = (ROOT / "src/skills/bloom/SKILL.md").read_text()
    for token in (
        "owning worktree",
        "git check-ignore",
        "not a symlink",
        "git -C <owning worktree>",
    ):
        assert token in source
    global_source = (ROOT / "plots/home/global.md").read_text()
    assert "only when the operator asks" in global_source
    assert "headless" in source and "--user-data-dir" in source
    assert "Never open, reuse or attach to the operator's browser" in source


def test_board_answers_order_only_the_verified_delivery_merge():
    """Both devices can order a merge. Other approvals keep their existing routes."""
    global_source = (ROOT / "plots/home/global.md").read_text()
    board = (ROOT / "src/skills/board/SKILL.md").read_text()
    assert "goes to it first through delivered `board`" in global_source
    pointer = "Before you act on a board answer, also a relayed one, follow the board skill"
    assert pointer in global_source
    reserved = (
        "a production deploy",
        "a secret change",
        "an account security setting",
    )
    merge_order = (
        "In every plot, a verified answer that accepts a delivery or orders its merge "
        "is the operator's order to merge that delivery's pull request"
    )
    for source, verb in ((global_source, "orders"), (board, "approves")):
        rules = re.findall(rf"never {verb} ([^.]+)\.", source)
        assert len(rules) == 1
        for item in reserved:
            assert item in rules[0]
        assert "merge" not in rules[0] and "exact-action consent" not in rules[0]
    assert merge_order in board and merge_order not in global_source
    assert "manager or the worker's bot may relay that order to the owning worker" in board
    assert "is the operator's exact-action consent for that action, once" in board
    assert "A refusal, hold or condition in any answer stands" in board
    assert 'Require `answer.source` to be `"phone"` or `"mac"`' in board
    assert "pickup --once" in board and "Answers without a verified source remain routine" in board
    assert "The relay carries the consent of the answer it relays" in board
    assert "goes to chat for confirmation" in board
    assert "Never post such a question, show its consent block in chat." in board
    merge = (ROOT / "src/skills/merge/SKILL.md").read_text()
    assert (
        "Accept only a later direct or relayed operator order in this session, a verified "
        "board order for this delivery "
        "(including a manager relay under the board skill), or a valid Hypergrowth grant"
    ) in merge


def test_board_action_buttons_approve_one_shown_action_through_the_matched_pickup():
    """A press approves only the five kinds, once, and the reserved routes stay outside."""
    global_source = (ROOT / "plots/home/global.md").read_text()
    board = "".join(
        (ROOT / "src/skills/board" / name).read_text() for name in ("SKILL.md", "actions.md")
    )
    consent = (
        "press of a board action button is the operator's exact-action consent for each "
        "commit, push, merge, pull request update or pull request comment it shows, once"
    )
    assert consent not in global_source
    assert "goes to it first through delivered `board`" in global_source
    option = (
        "The session that runs that action approves it only through its own single-use pickup "
        "against a fresh read of the target and the outgoing text. A changed target or text needs "
        "a new question. A relay of such an answer is only a notice."
    )
    assert option in board
    assert "exact-action consent for the one commit, push, merge, pull request update" in board
    assert "exact-action consent question for another session's action" in board
    assert "pickup --once --expect <expect file>" in board
    assert "Never post a button for a push or merge that deploys to production" in board
    assert "including a changed target, needs a new question" in board
    for kind in ("commit", "push", "merge", "pr-update", "pr-comment"):
        assert f"| `{kind}` |" in board
    for fits in ('"type":"multiple"', '"type":"rank"', '"type":"number"', '"type":"range"'):
        assert fits in board
    manage = (ROOT / "src/skills/plot-session/manage.md").read_text()
    assert "never post or relay one, because a relayed press or answer approves nothing" in manage


def test_a_failed_authenticator_request_restarts_only_after_the_tab_shows_it_ended():
    """Bug: a session asks the operator's phone while a code or emulator route exists, or starts
    the sign-in again after a YES whose result is uncertain and approves twice."""
    login = (DIST / "claude/skills/browser-login/login.md").read_text()
    assert "When it offers a verification code, enter the account's 1Password code" in login
    assert "Start the sign-in again, also after an expired request, only when the task tab" in login
    assert "close the state and start again" not in login
    assert "After an uncertain or any other result, report it and leave the request" in login
    global_source = (DIST / "claude/CLAUDE.md").read_text()
    order = "use the existing 1Password item's generated one-time code"
    assert order in global_source and "Do not approve another account" in global_source


def test_merge_checks_identity_and_ci_before_the_guarded_pinned_merge():
    """Replacement code must not inherit an earlier green result."""
    source = (ROOT / "src/skills/merge/SKILL.md").read_text()
    fork_stop = source.index("`isCrossRepository` is true")
    capture = source.index("Save `headRefOid` now")
    assert "stops without a merge when it differs from the head its bot's clean review" in source
    checks = source.index("`gh pr checks <number>`")
    all_skipped = source.index("Every check skipped")
    compare = source.index("compare/$merge_base...$merge_head")
    pinned_merge = source.index('--match-head-commit "$merge_head"')
    assert fork_stop < capture < checks < all_skipped < compare < pinned_merge
    fallback = source.index("gh pr list --head <branch> --state merged")
    assert fallback < source.index("No PR,")
    assert (
        "Select the unique matching merged PR whose `headRefOid` "
        "equals the current `git rev-parse HEAD`" in source
    )
    assert "If none or more than one match that head, stop" in source


def test_review_command_requires_unsandboxed_process_control():
    """Bug: a sandboxed reviewer cannot verify its child process containment."""
    source = (ROOT / "src/skills/cross-tool-review/SKILL.md").read_text()
    assert "process sandbox" in source


def _heading_above(lines: list[str], marker: str) -> str:
    index = lines.index(f"{{{{FILL:{marker}}}}}")
    return next(
        line.lstrip("#").strip() for line in reversed(lines[:index]) if line.startswith("#")
    )


def test_check_split_procedure_headings():
    base = (ROOT / "plots/code/plot.md").read_text().splitlines()
    for name, points in POINTS.items():
        source = (ROOT / "src/skills" / name / "SKILL.md").read_text()
        for point, heading in points.items():
            assert _heading_above(base, point) == heading
            assert f"`{heading}`" in source


def _section(text: str, heading: str) -> str:
    lines = text.splitlines()
    start = next(index for index, line in enumerate(lines) if line.lstrip("#").strip() == heading)
    following = lines[start + 1 :]
    end = next(
        (index for index, line in enumerate(following) if line.startswith("#")), len(following)
    )
    return "\n".join(following[:end])


def test_check_hub_fill_ins():
    for points in POINTS.values():
        for point, heading in points.items():
            fragment = (ROOT / "plots/slopmeister" / f"{point}.md").read_text().strip()
            for tool in ("claude", "codex"):
                rendered = (DIST / tool / "plots/slopmeister.md").read_text()
                assert fragment in _section(rendered, heading)


def test_check_plot_context_pointer():
    for name in ("slopmeister", "example-app", "example-client"):
        context = f"fields/{name}/CONTEXT.md"
        for tool in ("claude", "codex"):
            text = (DIST / tool / "plots" / f"{name}.md").read_text()
            assert text.count(f"`{context}`") == 1


def test_check_inject_spine():
    for name in ("slopmeister", "example-app", "example-client"):
        text = (DIST / "codex/plots" / f"{name}.md").read_text()
        assert text.count("| # | Step | Who acts | Produces | Do not |") == 1
        assert len(re.findall(r"^\| [0-9-]+ \|", text, flags=re.M)) == 9
    assert not (DIST / "codex/plots/inject.md").exists()


def test_client_plot_requires_the_outward_trace_check():
    """Escaping bug: the rule lands in inject and stops own projects, or a covered plot loses it."""
    for tool in ("claude", "codex"):
        required = {
            plot.stem
            for plot in (DIST / tool / "plots").glob("*.md")
            if "Invoke `rinse` before anything leaves" in plot.read_text()
        }
        assert required == {"example-client"}, tool


def test_external_review_provenance_stays_in_notes_and_handoff():
    """Shipping guidance must not put internal review details into customer change requests."""
    ship = (
        (ROOT / "src/skills/deliver/SKILL.md")
        .read_text()
        .split("### 2. Independent-review line\n", 1)[1]
        .split("\n### 3.", 1)[0]
    )
    assert "pull request or merge request" in ship
    assert "notes and handoff" in ship
    assert "--review-in-notes" in ship
    traces = (ROOT / "src/skills/rinse/SKILL.md").read_text().split("- Cryptic wording.", 1)[0]
    assert "`Independent review:`" in traces


def test_prune_preserves_mandatory_safety_and_the_changed_subject_bound():
    """Prune can otherwise drop mandatory safeguards or admit unrelated scoped-file repairs."""
    source = (ROOT / "src/skills/prune/SKILL.md").read_text()
    assert (
        "An item survives when it is a security, data-loss, authority or recovery matter" in source
    )
    assert "when required behavior fails without it" in source
    assert "when evidence shows a reachable harmful failure of the change" in source


def test_bloom_keeps_the_page_in_the_owning_worktree():
    """Bug: a page follows a link into another checkout or becomes tracked."""
    source = (ROOT / "src/skills/bloom/SKILL.md").read_text()
    for token in (
        "owning worktree before writing",
        "git check-ignore",
        "not a symlink",
        "git -C <owning worktree>",
    ):
        assert token in source
