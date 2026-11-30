# Action buttons

An action button lets one press approve one exact action. Use it only for these five kinds, on GitHub or GitLab:

| `kind` | When | `target` keys | `text` |
|---|---|---|---|
| `commit` | commit permission is `deny` | `directory`, `branch`, `head`, `tree` | the one-line message |
| `push` | a push to an existing remote branch needs an operator order | `directory`, `remote`, `branch`, `head` | none |
| `merge` | a merge order is due | `forge`, `repository`, `pull_request`, `branch`, `head`, `base` | none |
| `pr-update` | the title or body changes | `forge`, `repository`, `pull_request`, `updated_at`, `title`, `body_file` | the new body |
| `pr-comment` | a comment is due | `forge`, `repository`, `pull_request`, `body_file` | the comment |

`forge` is `github` or `gitlab`. `repository` names its host, as `github.com/owner/name` or `<host>/group/project`. `remote` is the one passwordless URL `git remote get-url --push --all origin` prints, and a push's `branch` the one `ship` pushes to. `directory` and `body_file` are absolute paths. A merge button runs a merge-commit merge, so post it only where the plot merges that way. For a squash or rebase merge, ask the verified merge question of the [board](SKILL.md) skill instead. A first push creates the branch, which `ship` refuses, so ask a consent question with its exact `git push` command instead. A commit or push button's `directory` is the session's primary worktree, where the fixed `ship` helper lives. For a companion repository, ask a consent question with options instead, because its commit and push follow the companion rules of `ship`. `head`, `base` and `tree` are full commit or tree hashes. `updated_at` is the live pull request's UTC timestamp. The body file holds exactly the text. Pickup refuses it when another account can write it or a folder on the way to it, because the command reads it again after the press. Write it with `chmod 600` into a folder that only you can write, and where the refusal names a path, fix that path or move the file. Never post a button for a push or merge that deploys to production, which the board cannot see.

Put `"actions"` with one to three `{"kind", "target", "text"}` objects in the question instead of `options` and `input`. A table may accompany them. The board builds each action's one fixed command from its target, so a question cannot widen what a press approves. The operator can press one button or write a note only. Show what the action loses or replaces in the context.

1. Post the question yourself, also as a managed worker, and tell your manager the number.
2. After the notice, read the live target again and write `{"kind", "target", "text"}` from those reads into an expect file. Write it at mode 600 in a folder only you can write, such as your scratch directory, because pickup refuses a file another account can change and keeps the answer. Take `head` and `tree` from `git rev-parse` and `git write-tree`, a pull request's `head`, `updated_at` and base branch as `branch` from `gh pr view` or `glab mr view`, `base` from `git ls-remote origin refs/heads/<branch>`, and keep the body file on disk unchanged.
3. Run `pickup --once --expect <expect file>`. It approves only a verified press whose action equals the expect file exactly and whose body file still holds the text. Then it prints `{"number", "approved", "note"}` with the approved action and its `command`, and exits 0. Otherwise it prints `"approved": null` with the reason and exits 1.
4. Run `approved.command` exactly as printed, once, through its usual route and gates. A merge runs through the merge procedure or the plot's merge route. Native approval, review, CI and the hold or condition in the note still apply. A failure with no effect may run the same command again. Any other change, including a changed target, needs a new question.

With two or three actions, `post` also offers Approve all, which approves each shown action once, and each single button says it approves only its own. Then write the expect file as a list with one entry per posted action in posted order and null where a fresh read failed, and pickup prints `approved` and `refused` lists, so run each approved command in posted order after reading its target again, and a refused or changed action stops alone.
