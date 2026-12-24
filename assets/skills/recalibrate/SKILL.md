---
name: groom
description: "Maintain affected docs and vault notes or audit a requested scope."
---

# Recalibrate

## Knowledge and documents

Read `fields/<plot>/CONTEXT.md`, `_system/guidelines/README.md`, relevant topic before delivery and `_system/guidelines/retrieval.md`. Never load local agreements, skills or command stubs as configuration. Before field, infrastructure, tool or decision answers use `rg` in `fields/<field>`, `knowledge`, `_system` under `SLOPMEISTER_VAULT`, excluding retros and archives unless relevant. Dispatcher, weekly measurement and `slopmeister` sessions may search all. Client sessions need an order to search, list or read another client field. Run `wc -c` before opening matches. Above 8 KB list headings with `rg -n '^#{2,6} '`, read intro then needed sections only, at most 8 KB each. If none match say so and use your knowledge.

Keep durable facts in owning notes, tooling, renders and Git metadata outside per `docs/vault-version-control.md`. Before pause or handoff fix authorized links, headings and routes. Leave and report protected, dirty, foreign or out-of-scope repairs.

Before editing a vault note, run `ikarus cellar status --porcelain -- <path>`. With `cellar.sync = "drive"`, run `ikarus cellar adopt -- <path>` on a change. On every other host, macOS and Linux, compare the note's hash with the one its sender names and commit the note on a match. Leave and report another session's other changes. After editing, commit by name with `ikarus cellar commit "One line" -- <vault-relative path>` and confirm it shows clean. Retry exit 75, a busy lease. Other failures leave the task unfinished. No step needs approval.

Read local mirrors with filesystem tools and use the signed-in browser for Drive. Overwrites, deletions and sharing changes need the specific action and target through native approval. Follow the owning vault note and `docs/drive-access.md`. Query folders live for filing and drafts. Preserve references and authorized audiences. Google-native pointers are not payloads. Failed or incomplete reads are unknown.

`recalibrate` takes a target: by default the current change (planned work and docking), or a wider target (one note, a field, a folder or the whole vault). Repository and planet documentation rules win. Outside docking, this adds no mandatory duty to planets that do not require it and grants no new edit, commit or external-write authority.

## The current change

Maintain only the documents the current change affects, plus one docking case: moving a used field test route's last-worked date and confirming any surgical field-note test-route update is committed cleanly. Read changed behavior and its owning documents, follow the vault context to affected notes, keep one owner per fact and link instead of copying.

List every affected repository document and vault note with one action (`update`, `cut`, `merge` or `move`, naming destinations) in `## Plan` (spine) or session notes (freeform), and include the paths in scope. If none apply, write `none` with a one-sentence reason.

When edits are authorized, apply the list before proof and review (or freeform handback): replace wrong content in place, cut stale or repeated claims, merge useful detail into its owner and repair direct links, headings and entry routes. Preserve unique decisions with reasons, safety gates and evidence needed for pending review. Follow the global writing standard and global vault commit rules (check status before editing, commit by name when done, never fold foreign changes, report protected or out-of-scope repairs). Read the result as its user, follow affected links and run applicable [checks](#checks).

Reviews check the same list and content. A conflict is an edit that removes a decision with its reason or a safety gate, contradicts a binding document such as an ADR, chooses between two owners that disagree, or touches a protected, dirty or foreign note. Stop before a conflicting edit and before any remote write, keep the notes and ask the operator. An edit of `recalibrate` to an executed instruction (skill, planet or global source) is not routine and stops for existing review rules before any remote write.

Other document gaps are routine: docking finishes them within scope and authority without a question, reconstructs a missing list or unjustified `none`, runs checks and commits eligible named paths via the existing repository or vault route (a repository with no authorized unmerged delivery path stays protected, report its gaps). Name changed documents or why none changed in the handback.

## A wider target

Audit the target read-only without editing, moving or deleting anything. Run [checks](#checks) across the whole target (including a parent `_INDEX.md` row routing into it) and verify every discovery claim with a direct read or `ls`.

Report one line per finding grouped by check, naming file, finding and proposed fix (showing what survives for collapse/delete, where corrections and 🛑 gates always survive). End with trend numbers: unresolved links, markdown orphans and target size. WORKLOGs, dated `comms/` drafts, templates, To-Do files and intended leaf-name tag collisions are not findings.

Apply only items the operator picked as a separate step (an order naming fixes, such as weekly housekeeping, counts as the pick). Follow the global vault guard per picked note: leave foreign changes, commit an adopted change before editing, edit and commit by name (`ikarus cellar commit "<one line>" -- <path>...`), committing a merge destination before deleting and committing its source. Conflicts stop the edit. Repository docs follow the task's repo route. Never retrofit tags vault-wide unasked, and always propose map-of-content retirements.

## Checks

1. Broken links and orphans (use Obsidian queries below for whole-vault runs, otherwise resolve target links against vault files).
2. Index and status drift: README frontmatter is canonical, and `_INDEX.md` rows and status headings must mirror it.
3. Tag drift against `_system/TAG_TAXONOMY.md`.
4. Session-memory bloat against "The vault is not your memory" in `_system/guidelines/documentation.md`: process-narrating `research/` notes, superseded drafts, per-session duplicates, orphaned handoffs/scaffolding, transcript-length WORKLOGs, restatements of linked sources, and session registers/queues/banners. Collapse closed tickets and withdrawn tracks to outcome plus pointer.
5. Field test routes: flag routes whose last-worked date is older than eight weeks and routes that repeat or contradict each other, proposing to cut or merge them so each field keeps a few short routes.
6. Size: largest files and attachment weight in the target, plus repository doc and size checks.

The Markdown filesystem is authoritative. Optional read-only Obsidian queries enrich whole-vault audits and never block file checks on failure. Run from the prepared workspace, setting `VAULT_SCOPE` to the target's absolute vault folder (or vault root) in the same shell invocation (for one note, pass that note path to `grep`):

```
ikarus cellar obsidian -- vault=obsidian unresolved verbose   # broken links and referrer
ikarus cellar obsidian -- vault=obsidian unresolved total     # number to track over time
ikarus cellar obsidian -- vault=obsidian orphans | grep '\.md$'  # unlinked markdown
ikarus cellar obsidian -- vault=obsidian tags counts sort=count  # tag census
```

```
if [[ ${VAULT_SCOPE-} != /* || ! -d ${VAULT_SCOPE-} ]]; then
    printf '%s\n' 'Set VAULT_SCOPE to an existing absolute vault folder.' >&2
    exit 2
fi
grep -rlE '^\|.*\[\[[^]]*[^\\]\|[^]]*\]\]' --include="*.md" -- "${VAULT_SCOPE%/}/"  # unescaped alias pipe in a table row
```

The trailing slash follows a symlinked target root. Grep exit 0 means matches, 1 clean, any other exit incomplete. The adapter supplies closed stdin and preserves status: 2 refuses a non-read-only operation, 124 timed out and 127 Obsidian unavailable. Continue filesystem checks after any optional adapter failure (`_system/guidelines/retrieval.md` owns retrieval rules).
