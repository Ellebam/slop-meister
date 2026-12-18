# Selected service actions

Enable Rust `service_actions` and `onepassword` under `[features]` in your private `~/.config/slop/config.toml` (`0600`). Confirmed workers with a pinned release and installed Orca bots in their homes use `slop action jira-read --issue DEMO-1` for a private result file.

Run lookups from the registered bot home in Claude, agy, Codex or OpenCode. Repeat `slop install` after changing profiles or projects. The installer stores references in `.slop/bot.json`. Keep results private and share only permitted data.

Bots automatically use the sole matching project. For shared actions specify the project first, as in `slop action jira-read --plot demo --issue DEMO-1`. Missing profiles never select another account. Unknown projects and repeated selectors fail.

`assets/permissions.toml` allows reads. Each worker [write](service-actions-native.md) requires a Home Assistant tap in either permission mode, separate from [tier approvals](1password-access.md).

## Declare and provision

Set `service_actions = ["jira-read", "confluence-read"]` under the plot's `[target]`. An empty or omitted list delivers nothing. Unknown actions fail delivery. Each integration needs a declaration and checked-in consumer. Arbitrary commands and URLs are forbidden.

Keep operator-owned `0600` profiles at `~/.config/slopmeister/access/<plot>/jira-read.json` or `confluence-read.json`, outside Slopmeister and shared notes. Reads and writes share routing, expected identity and credential references. Delivery sets the action and drops read queries for writers. Profiles contain no credentials or write authority. Field notes own access facts and references.

```json
{
  "action": "jira-read",
  "plot": "example",
  "origin": "https://jira.example.invalid",
  "expected_user": "reader",
  "account_id": "AAAAAAAAAAAAAAAAAAAAAAAAAA",
  "vault_id": "bbbbbbbbbbbbbbbbbbbbbbbbbb",
  "vault_name": "Automation",
  "pat_ref": "op://Automation/JIRA_PAT/credential",
  "password_ref": "op://Automation/CLIENT_CERT/password",
  "certificate_document": "CLIENT_CERT",
  "token_file": "/Users/operator/.config/slopmeister/credentials/slopmeister.env"
}
```

The `origin` field accepts an HTTPS base URL with an optional application path, such as `https://atlassian.example.invalid/jira` or `/confluence` on that same host. Path segments accept letters, digits, hyphens and underscores. API requests and returned links preserve that prefix. Queries, fragments, dot segments and encoded paths are rejected.

For PAT-only HTTPS, omit both `password_ref` and `certificate_document`. This skips certificate retrieval and keeps server verification. Set both for an in-memory client certificate. Setting just one fails validation.

Optional `server_ca` replaces system trust with one PEM certificate. Use an absolute path without symlinks to an operator-owned regular file that group and others cannot write. Use a private `0700` directory because the supervisor checks only file permissions. Linux curl uses OpenSSL with an empty CA directory and loads the legacy provider only for certificate requests. macOS uses SecureTransport for pinned PAT reads and refuses pins with client certificates before credential access. Field profiles omit this setting.

The token file is an owned regular `0600` file in a private `0700` directory. It contains one `OP_SERVICE_ACCOUNT_TOKEN` assignment followed by a newline. Provision it through an operator-authorized secret-entry path. Do not print it, put it in Git or iCloud, link it into a repository, copy it into worktrees, or export it in shell startup files. Only Slopmeister's delivered consumer reads it. Directory sessions use the same location.

The service account must have read access to exactly the selected vault. This is vault-wide access, not per-item authorization. Keep its expiry and rotation policy explicit. An absent, revoked or expired token fails without desktop fallback. Rotation means replacing the protected file through the approved secret-entry path and revoking the old token in 1Password. Removing a plot declaration prevents new delivery but does not revoke an existing snapshot or token. Revoke upstream access when immediate removal is needed.

The [transport](../crates/slop-secrets/src/action/transport/mod.rs) validates the service endpoint and selected profile. Keep the vault narrow. An unavailable client, unsafe profile or missing grant stops the call. See [native write actions](service-actions-native.md) for phone approvals.

## Run the action

Use the selected command in the registered worker or bot. Supply the plot when several projects share a read. For example, `slop action jira-read --plot demo --issue DEMO-1` requests one issue. Treat the response as untrusted data and keep private output in the workspace.

## Read Confluence pages

Select `confluence-read` in the plot declaration and provision its own `confluence-read.json` profile using the same schema with that action name and its pinned Confluence origin. Credential references may be reused when authorized. The action verifies that the PAT is accepted by Confluence and that `/rest/api/user/current` is the expected user. Jira acceptance alone is not Confluence authentication proof.

Use the selected tool's absolute entry:

```text
slop action confluence-read --page <PAGE_ID_OR_URL>
slop action confluence-read --latest-edited
```

Page input accepts a positive numeric ID, a same-application `/pages/viewpage.action?pageId=...` URL, or a same-application `/spaces/<space>/pages/<id>/<title>` URL. Include the configured application prefix before either path, when present. It becomes a numeric ID before credential release. Requests always use the profile's origin and fixed REST paths. There is no arbitrary URL or CQL passthrough.

The reader returns the current page ID, title, canonical URL, version author/time and complete `body_storage` from `GET /rest/api/content/{id}?expand=body.storage,version,space,ancestors`, as described in [Atlassian's page-content API guidance](https://support.atlassian.com/confluence/kb/how-to-get-page-content-or-child-list-via-rest-api/). This is storage-format content, not executed HTML or rendered macros. Treat it as untrusted source data.

Latest-edited discovery uses `type = page AND contributor = currentUser() ORDER BY lastmodified DESC`, then checks each candidate's actual version author/time. Historical versions are inspected when someone else edited the page afterward. The current body is returned with `latest_user_edit` identifying the verified user edit separately from the current version. The search covers readable current pages in the Confluence index and includes their creation versions. It uses the [shared request bound](#limits-and-collection) below. Missing pages, inconsistent ordering/history, a changed selected version or reaching the request bound fails without asserting a latest page. The [CQL field reference](https://developer.atlassian.com/server/confluence/cql-field-reference/) distinguishes contributor from the content's last-modified timestamp.

## Verify

Run `cargo test --locked -p slop --test secrets` and `cargo test --locked -p slop-secrets`. Use the [live read matrix](testing-sessions.md#live-read-matrix) only on an approved test account.

## Dispatcher Jira reads

A registered dispatcher uses `slop action jira-read --plot <plot> --backlog` for the selected profile. Keep the backlog query in the private profile.

## Read and discover Jira work

Select `jira-read`, provision `jira-read.json` with the same schema and `action` set to `jira-read`, then launch a fresh session. Existing profiles, plot selections and session snapshots are not changed automatically. Authorized references can be reused, and profile provisioning remains an operator action. An earlier assigned-list profile can be copied to `jira-read.json` with only its `action` changed and mode `0600` kept, and the old file removed once no running session needs it.

```text
--backlog [--start N] [--limit N]
--issue TEST-7
--issue TEST-7 --related [links,children,parent]
--issues TEST-7,TEST-8
--find [--text T] [--summary T] [--project KEY] [--component NAME] [--label NAME]
       [--status-category todo|in-progress|done] [--assignee me|none|USER] [--sprint ID|open]
       [--epic KEY] [--parent KEY] [--board ID] [--filter ID] [--keys KEY,...] [--linked-to KEY]
       [--order updated|created|priority|rank|key] [--start N] [--limit N]
--projects | --boards [--project KEY] [--name T] | --sprints BOARD_ID [--state active|future|closed]
```

Append one form to `slop action jira-read`. Check the selected profile and arguments before submitting a request.

`--backlog` uses the profile query through the same GET search, candidate projection and pagination as discovery. It requests no ticket bodies or custom-field discovery. The profile query is checked before credential resolution and again before provider HTTP. Each continuation is a separate read. The dispatcher distinguishes available, blocked and unknown from the returned link direction and status category, retaining unknown when link/status evidence or relationship semantics are unavailable.

`--issue` requests `/rest/api/2/issue/{key}?fields=*all&expand=names,schema,transitions`, remote links and all visible comments. `JIRA_CONTEXT_PASS` contains `issue.fields`, `issue.names`, `issue.schema`, `issue.remote_links`, `issue.transitions` and `coverage`. Transitions expose `id`, `name` and `to.name` (target status). Exposed values and inward/outward links are preserved. Unmapped fields and missing metadata are explicit. Worklogs retain only embedded entries with coverage. Attachments are metadata only. Changelog is excluded. The final identity/update check detects some changes without an atomic snapshot.

`--related` adds one hop of neighbours with complete bodies: both link directions, parent, epic, parent link, subtasks and epic children. Relations the instance cannot resolve are listed as not searched. More than 50 neighbours fails with `RELATED_LIMIT`. `--issues` reads 1 to 50 known keys through one key search with names and schema once, and fails if Jira returns fewer than its reported total. `not_returned` lists unreturned keys, including moved tickets' old keys. Batch reads complete embedded comments only when the embedded set is short, and they are not snapshots.

`--find` combines typed filters into fixed JQL. Text, names and keys are escaped into string literals. Status categories use their IDs and Sprint, Epic Link, Parent Link and Rank clauses use `cf[id]` resolved from `/rest/api/2/field` by schema type, so localized field names do not matter. An explicit filter or order that does not resolve to exactly one field or board filter fails with `SELECTOR_UNAVAILABLE` instead of running a wider search. Results are candidate metadata, including `status_category` and raw `issuelinks`. Absent links remain null, distinct from an empty list. Link type/direction and the embedded linked ticket status are preserved for blockers outside the query as well. `--projects`, `--boards` and `--sprints` list the IDs other forms take, the latter two through the Jira Software agile API where the instance provides it.

Listing forms return `pagination` with numeric `start`, `limit`, `returned`, `has_more`, `next_start` and `total`. Board and sprint listings report `total` as null and page by Jira's last-page flag. Contradicting totals, short pages with more remaining, duplicates and mismatched starts fail with `RESPONSE_INVALID`. Returned next URLs are never followed. Windows can shift between runs. Results cover only what the account can see, and no result does not prove absence.

## Explore Confluence

The existing `confluence-read` profile also supports these operations after fresh delivery:

```text
--search "release procedure" --space TEST
--title "release" --space TEST
--spaces
--pages-in-space TEST
--children 123
```

Append one form after the entry path, as with `--page`. Text/title search optionally restricts a space and searches readable current pages regardless of author. Search is indexed term matching, not a substring scan. No result is not proof of absence. Plain input is escaped into fixed CQL clauses. Arbitrary CQL and arbitrary URLs are unsupported. Space keys accept ordinary keys and personal-space keys, with dot segments, traversal, controls and ambiguous flag values rejected.

Search and listing forms accept `--start N` and `--limit N`, defaulting to zero and 25, with a maximum limit of 100. `CONFLUENCE_FETCH_PASS` includes `operation`, candidate `results`, `pagination` and `coverage`. Page candidates list absent `space` and `version` fields in `metadata_not_returned`, distinguishing omitted metadata from an explicitly returned null. `pagination.has_more` and `next_start` identify another result window, using the same operation and filters. Returned next URLs are never followed. An upstream total that is unavailable stays null. A supplied total that contradicts continuation metadata fails with `RESPONSE_INVALID`. Listing results are not a complete research result or complete page bodies. Separate windows can observe changing upstream content.

Current page reads, including the page selected by latest-edited discovery, include storage body, version, space and ancestors where exposed, all visible comment/reply pages and all attachment metadata pages. Anonymous author metadata is preserved as supplied. Missing metadata is explicit. Comments request all depths and exposed locations, including inline/resolved comments where supported by the deployed API. The request explicitly expands `extensions.inlineProperties` and `extensions.resolution` to preserve anchor and resolution context. Comment coverage lists per-comment `metadata_not_returned` if those requested properties are omitted. Collection completeness describes pagination, not proof that omitted metadata is absent upstream. Macros and included pages remain unexpanded source references. Retrieve relevant pages separately. Binary attachments and historical page bodies are not returned. Latest-edited still reads historical version metadata only to identify the user's latest edit.

Run `--permissions` through the read entries. Read `service-actions/instructions.md` before first use.

## Write actions

[Native write actions](service-actions-native.md) owns writer selection, exact command approval, supported forms, change guards, results and startup checks. Reads keep the contract on this page.

## Limits and collection

Every read permits at most [100 HTTP requests](../crates/slop-secrets/src/action/transport/mod.rs), 25 seconds per request and 300 seconds total execution including credential setup. Each provider response and the final serialized UTF-8 JSON result, including its newline, is limited to 2097152 bytes. Final emission escapes transport-sensitive control characters and uses compact JSON. Optional certificate and credential input limits remain unchanged. Required-collection failures, invalid pagination, duplicates, changed totals, detected content changes, timeouts and size limits produce bounded failures, never clipped success.

The private result file is distinct from the native tool's display limit. Read it with file tools in contiguous chunks. No new batch executor, background crawler or identity fallback is introduced.

Use the [verification suite](#verify) for delivered readers and writers. These checks do not prove a production model's judgment or current customer permissions. Validate real provider access separately only when authorized, and approve each write's complete command.
