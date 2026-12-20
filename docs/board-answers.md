# What a board answer means

This page owns what an answer on the [decision board](board.md) orders, how its source is recorded and what the operator accepts about forged answers.

For a question about an exact action, show the action, its target, what it loses or replaces, and the complete outgoing text in the context. For a proposed merge, include the repository, pull request, head commit and base commit. If either commit changes, the question describes an older merge.

## Where an answer came from

An answer is verified when it comes from a device the board's settings name. The setting `operator_device_id` names the operator's computer, and pickup then includes `source: "mac"`, whatever system that computer runs. The setting `operator_phone_device_id` names the phone, and pickup includes `source: "phone"` when both the operator login and that device match. Each value is the device's stable Tailscale node ID, and the two must differ. With equal values no answer is verified. A local board records `source: "local"` for every answer. Other answers omit the field.

A `local` source approves an [action button](board-actions.md) press only on a local board whose `actions` setting is on, and never a merge button press. Every other local answer stays a routine choice, because every process of the user reaches the local page.

## Single-use pickup

When losing a reply is preferable to delivering it twice, `pickup --once` removes the answered question in the same database transaction that reads it. Concurrent single-use pickups return the answer to at most one caller. An unanswered question stays open. Ordinary pickup keeps its retry behavior. A single-use pickup counts deliveries by that command. It cannot tell whether a reader acted on an answer.

## What a verified answer orders

In every plot, a verified phone or computer answer that accepts the displayed delivery or orders its merge orders the merge of that pull request. The session checks the single-use pickup against its pending question and both commits against the live pull request. It honors a refusal, hold or condition in any answer. A manager can relay the verified order, its target and the verbatim answer to the owning worker. Answers without a verified source settle routine choices only.

A verified press of an action button is the operator's exact-action consent for the one action it shows, once. An Approve all press is that consent for each action it shows, once each. So is a verified answer choosing the option that approves one other exact action shown with its target and text. The session that runs it posts and picks it up itself, and a relay is only a notice. For limits on these answers, see [what an answer means](../assets/skills/board/SKILL.md#what-an-answer-means) and [operator orders](../assets/home/global.md#operator-orders). Acceptance alone never covers a production deploy. Native approval and Hypergrowth have separate checks. Notice mail carries no order.

## Diff review waivers

Only the owning worker can pick up a waiver. After two failed diff rounds and exhaustion of the configured limit, `slop review replace --mode diff --status` can offer a separate `waiver` question for a guide procedure objection. Verify the security result, proof and commits. Post that object unchanged on the remote board. The operator must choose “Waive this diff review” on a verified phone or computer without adding a note. An extra round, local answer or manager reply grants no waiver.

Run `slop board pickup --once --board remote --run RUN --number NUMBER` from the primary workspace. The board keeps the answer until pickup saves the receipt and acknowledges it. Retry that same pickup if acknowledgement is uncertain and the question is still listed. The receipt expires 24 hours after first take. Use `slop deliver --check --diff-waiver NUMBER` and keep that flag on each authorized member delivery. A retry must match the same review, frozen candidates, member commits and destinations. The failed verdict stays visible. All other checks and separate push and merge permissions still apply.

## What the operator accepts

Root on the board's machine could forge a merge order, an exact-action answer or an action button press, and an agent process on the operator's computer could submit any of them through the board's data routes. On a local board with `actions` on, any process of the user could press a button the same way, so that board refuses a merge button press. Set a board up only where the operator accepts this.
