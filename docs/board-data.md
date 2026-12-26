# Board data routes

This page owns the JSON routes on the [decision board](board.md)'s address that the Decisions panel of the Star Map and the local answer page use, and the origins they accept. An origin is the scheme, name and port of a web page, such as `https://viewer.example.ts.net:8444`.

## Reading questions

`GET /api/questions` returns `{"device", "questions"}`. `device` is `mac`, `phone`, `local` or `none`, the source an answer from this request would record. Each open question, newest first, carries `number`, `token`, `run`, `environment`, `plot`, `title`, `context`, `recommendation`, `options`, `input`, `table`, `actions`, `approve_all`, `images` and `posted` in Unix seconds. `input` is `{"type": "single"}` when the question sets none, and `table` and `actions` are null when absent. Otherwise `input` and `table` are the stored shapes the [board skill's formats](../assets/skills/board/SKILL.md#formats) define, such as `{"type": "range", "min": 0, "max": 24}` and `{"headers": [...], "rows": [[...]]}`.

When the board process has `IKARUS_PLANETS`, the reply also includes a `planets` object mapping planet keys to display names, while each question's `plot` stays the key. Without that setting, the reply has no `planets`.

`images` lists the question's screenshots in the order the agent named them, each as `{"position", "type", "bytes"}`, where `position` counts from 1 and `type` is `image/png` or `image/jpeg`. It is an empty list without screenshots. `GET /api/image/<number>/<position>` returns `{"number", "position", "type", "data"}` with the file as base64 in `data`, so a page shows it as a `data:` URL. It has the same operator, `Origin` and `Host` checks as `GET /api/questions`. A question with an answer or a removal has no images, so the route returns status 404 with `{"error"}`.

A non-null `actions` list makes an action question. Show one button per action and Approve all when `approve_all` is true, and ignore `options` and `input`. Each action carries `kind`, `target`, `text` and the fixed `command` a press approves, as [board action buttons](board-actions.md) describes. Show the saved command verbatim, including an older executable name. This example shortens the token and commits.

```json
{"number": 1, "token": "2AEV…", "run": "run_aaaaaa01", "environment": "mac", "plot": "code",
 "title": "Push and merge the task branch?", "context": "One push, then the merge of pull request 7.",
 "recommendation": "Approve all.", "options": [], "input": {"type": "single"}, "table": null,
 "actions": [
  {"kind": "push", "text": "",
   "target": {"branch": "task-1", "directory": "/work/repo", "head": "aaaa…", "remote": "git@github.com:owner/repo.git"},
   "command": "slop deliver --push-only --cwd /work/repo"},
  {"kind": "merge", "text": "",
   "target": {"base": "bbbb…", "branch": "main", "forge": "github", "head": "aaaa…", "pull_request": 7, "repository": "github.com/owner/repo"},
   "command": "gh pr merge 7 --repo github.com/owner/repo --merge --match-head-commit aaaa…"}],
 "approve_all": true, "posted": 1796331770}
```

## OpenDIL documents

On a known Rust board, post the [question object](board.md#question-and-answer-formats) with the exact first line `#!opendil/v1` in `context`. The marker counts toward the 4,000 character limit. Plain text keeps the existing form. Rust checks the complete document before insert, including attachment keys, enabled controls, names, bounds and choice positions. Unknown versions fail. Keep actions and ranking on plain questions.

Use Markdown and stock OpenDIL components. Use quoted strings and JSON literals in braces. For code use `CodeBlock`. Leave out scripts, callbacks and directives. The upstream checker supplies the vocabulary. The table maps only controls that send answers.

| Board fields | Named controls | Answer |
|---|---|---|
| No input or options | `input` named `answer` | `note` |
| Options only | `radio-group` or `segmented-control` named `answer` | `choice` and `option` |
| `multiple` | One unchecked checkbox per option named `choice1`, `choice2` and so on | Positions in `value` |
| `number` | Slider named `answer` | Integer in `value` |
| `range` | Sliders named `low` and `high` | Two ordered integers in `value` |

Start single choices unselected. Give each option its position as a string, starting at `"1"`. Use the same order and labels as the board. Give each slider an integer `value` and matching `min` and `max`. The step is 1. Edit each slider to set the answer. The page shows the proposed answer outside the frame. Check it before pressing Send.

Add `<AsyncImage query="Map" attachment="1"/>` for the first image. A radio can wrap the image and its caption. The agent route takes base64 PNG or JPEG files in `question.images`. The local page and Decisions fetch each image through its authenticated route. They give only the document and image data to the isolated frame. The parent holds the form token and sends the ordinary answer fields. The server checks them against the stored question.

### Hologram

Run `node host/dil/bloom.mjs < question.json > bloom-map.html` in a private workspace with the HTML file ignored. Use the same checked question object and inline base64 images. Review the text and images before publishing through `hologram`. The page includes its own renderer and a copy of the images. It has no answer channel. Holodeck serves the page in its scripts-only sandbox.

### Updating the renderer

The local board and Decisions load the same renderer as `hologram`. Rust serves `host/dil/bloom.js.gz` at `/dil/renderer.js`. The board opens it in a sandboxed frame with a private message channel. Holodeck already supplies its own sandbox, so `hologram` includes the renderer directly.

Build the matching OpenDIL revision with Node 24, `npm ci`, `node rust/generate.mjs --check` and `npm run build:package` in its checkout. From this checkout run `node host/dil/build.mjs /path/to/opendil --check` to verify the Rust source and vocabulary, browser assets, notices and hashes. Omit `--check` only when updating them together. Ordinary Rust builds use the committed files.

## Answering and removing

`POST /api/answer/<number>` and `POST /api/remove/<number>` take form fields as `application/x-www-form-urlencoded`. Positions count from 1. Send `token` once and an optional `note`. A single choice sends `choice`. A multiple choice sends one `value` per ticked option. A rank sends one `value` per rank in rank order, with every option once. A number sends one `value` and a range sends the lower and then the upper `value`, each with `use=yes`, because without it the slider counts as unset. An action question sends `action=<position>`, or `action=all` when `approve_all` is true. A removal sends `token` alone.

The reply is `{"number", "outcome"}`, or status 400 with `{"number", "error"}`, for example for a stale token or an empty answer. `stored` means this answer or removal was the first and is kept. `taken` means the question already had an answer, `removed` that the operator already removed it, and `gone` that it no longer exists because its session withdrew it or picked up its answer.

## Allowed origins

The data routes check the operator and the device source of each request. An answer or a removal also needs the question's token. In remote mode, they also accept only a request whose `Origin` is listed in the setting `ikarus_origins`, one string of space-separated HTTPS origins, which the deploy writes from `decision_board_ikarus_origin`. Every other origin, `null` and a missing `Origin` get status 403 without `Access-Control-Allow-Origin`. An allowed reply names its origin in that header with `Vary: Origin`. A browser sends no `Origin` with a same-origin read, so the Star Map reads the board cross-origin. The board answers no preflight, so the Star Map sends only a plain GET and a form-encoded POST without custom headers. The tailnet connection carries the identity, so no credentials mode is needed.

In local mode, the board's own origin is `http://127.0.0.1:<port>`, and `ikarus_origins` in `board.json` may add more, such as a Star Map on this machine. Every request needs exactly one `Host` header equal to `127.0.0.1:<port>`, so `localhost`, another name or a second header gets 403. A read without `Origin` gets its reply without `Access-Control-Allow-Origin`. A read with `Origin`, and every answer or removal, needs exactly one allowed `Origin`, else 403 without that header. `GET /` serves the built-in answer page. It uses these routes, runs only its own script, which its Content Security Policy allows by its hash, and sets every value as text.
