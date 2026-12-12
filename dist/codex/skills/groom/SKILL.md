---
name: groom
description: "Keep repository documentation and vault knowledge correct, short and in one place, and audit and debloat one note, a field, a folder or the whole vault. Use in plots that require it during planned work, at harvest in every plot, when asked to maintain a named scope, or to audit, debloat or clean up the vault."
---

# Groom

Groom takes a target: by default the current change (planned work and harvest), or a wider target (one note, a field, a folder or the whole vault). Repository and plot documentation rules win. Outside harvest, this adds no mandatory duty to plots that do not require it and grants no new edit, commit or external-write authority.

## The current change

Maintain only the documents the current change affects, plus one harvest case: moving a used field test route's last-worked date and confirming any surgical field-note test-route update is committed cleanly. Read changed behavior and its owning documents, follow the vault context to affected notes, keep one owner per fact and link instead of copying.

List every affected repository document and vault note with one action (`update`, `cut`, `merge` or `move`, naming destinations) in `## Plan` (spine) or session notes (freeform), and include the paths in scope. If none apply, write `none` with a one-sentence reason.

When edits are authorized, apply the list before proof and review (or freeform handback): replace wrong content in place, cut stale or repeated claims, merge useful detail into its owner and repair direct links, headings and entry routes. Preserve unique decisions with reasons, safety gates and evidence needed for pending review. Follow the global writing standard and global vault commit rules (check status before editing, commit by name when done, never fold foreign changes, report protected or out-of-scope repairs). Read the result as its user, follow affected links and run applicable [checks](#checks).

Reviews check the same list and content. A conflict is an edit that removes a decision with its reason or a safety gate, contradicts a binding document such as an ADR, chooses between two owners that disagree, or touches a protected, dirty or foreign note. Stop before a conflicting edit and before any remote write, keep the notes and ask the operator. A groom edit to an executed instruction (skill, plot or global source) is not routine and stops for existing review rules before any remote write.

Other document gaps are routine: harvest finishes them within scope and authority without a question, reconstructs a missing list or unjustified `none`, runs checks and commits eligible named paths via the existing repository or vault route (a repository with no authorized unmerged delivery path stays protected, report its gaps). Name changed documents or why none changed in the handback.

## A wider target

Audit the target read-only without editing, moving or deleting anything. Run [checks](#checks) across the whole target (including a parent `_INDEX.md` row routing into it) and verify every discovery claim with a direct read or `ls`.

Report one line per finding grouped by check, naming file, finding and proposed fix (showing what survives for collapse/delete, where corrections and 🛑 gates always survive). End with trend numbers: unresolved links, markdown orphans and target size. WORKLOGs, dated `comms/` drafts, templates, To-Do files and intended leaf-name tag collisions are not findings.

Apply only items the operator picked as a separate step (an order naming fixes, such as weekly housekeeping, counts as the pick). Follow the global vault guard per picked note: leave foreign changes, commit an adopted change before editing, edit and commit by name (`slopmeister-vault commit "<one line>" -- <path>...`), committing a merge destination before deleting and committing its source. Conflicts stop the edit. Repository docs follow the task's repo route. Never retrofit tags vault-wide unasked, and always propose map-of-content retirements.

## Checks

1. Broken links and orphans (use Obsidian queries below for whole-vault runs, otherwise resolve target links against vault files).
2. Index and status drift: README frontmatter is canonical, and `_INDEX.md` rows and status headings must mirror it.
3. Tag drift against `_system/TAG_TAXONOMY.md`.
4. Session-memory bloat against "The vault is not your memory" in `_system/guidelines/documentation.md`: process-narrating `research/` notes, superseded drafts, per-session duplicates, orphaned handoffs/scaffolding, transcript-length WORKLOGs, restatements of linked sources, and session registers/queues/banners. Collapse closed tickets and withdrawn tracks to outcome plus pointer.
5. Field test routes: flag routes whose last-worked date is older than eight weeks and routes that repeat or contradict each other, proposing to cut or merge them so each field keeps a few short routes.
6. Size: largest files and attachment weight in the target, plus repository doc and size checks.

The Markdown filesystem is authoritative. Optional read-only Obsidian queries enrich whole-vault audits and never block file checks on failure. Run from the prepared workspace, setting `VAULT_SCOPE` to the target's absolute vault folder (or vault root) in the same shell invocation (for one note, pass that note path to `grep`):

```bash
slopmeister-vault obsidian -- vault=obsidian unresolved verbose   # broken links and referrer
slopmeister-vault obsidian -- vault=obsidian unresolved total     # number to track over time
slopmeister-vault obsidian -- vault=obsidian orphans | grep '\.md$'  # unlinked markdown
slopmeister-vault obsidian -- vault=obsidian tags counts sort=count  # tag census
```

```bash
if [[ ${VAULT_SCOPE-} != /* || ! -d ${VAULT_SCOPE-} ]]; then
    printf '%s\n' 'Set VAULT_SCOPE to an existing absolute vault folder.' >&2
    exit 2
fi
grep -rlE '^\|.*\[\[[^]]*[^\\]\|[^]]*\]\]' --include="*.md" -- "${VAULT_SCOPE%/}/"  # unescaped alias pipe in a table row
```

The trailing slash follows a symlinked target root. Grep exit 0 means matches, 1 clean, any other exit incomplete. The adapter supplies closed stdin and preserves status: 2 refuses a non-read-only operation, 124 timed out and 127 Obsidian unavailable. Continue filesystem checks after any optional adapter failure (`_system/guidelines/retrieval.md` owns retrieval rules).
