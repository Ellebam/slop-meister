# Set up secret access

[Secret requests and limits](1password-access.md) · [Host route](../host/README.md#home-assistant-approval-route)

## Set up a machine

Choose a custom vault that holds the two service-account tokens and nothing else. No service account may read this token vault, including CI readers. Only the operator's own login reaches it to set up a machine and to change a token. Give tier one read access to its selected vaults. Give tier two the intended read and write access, including read access to all tier-one vaults.

Provision the existing private store through the operator's approved secret-management route. Use an owned `0700` directory at `~/.config/slopmeister/op` and owned, single-link regular files with mode `0600`. Keep values out of the checkout, command arguments, output and logs. See the [tier reader](../crates/slop-secrets/src/tier/mod.rs) and [approval client](../crates/slop-secrets/src/approval/mod.rs).

- Keep `tier-one.token` and `tier-two.token` separate. List each permitted vault by name and ID under `tier-one` or `tier-two` in `tiers.json`.
- For the existing managed Home Assistant service, `home-assistant.json` holds the private HTTPS `ask_url`, `answer_url` and separate answer `token`. Never use a Home Assistant login token. Follow the [approval guide](../host/approval.md).

Enable `onepassword` and `home_assistant` under `[features]` in the private configuration. For fallback, check that the 1Password app and CLI are integrated on the workstation. Check `ikarus doctor` before using the route. Stop on missing enrollment or invalid access. Token creation and rotation require separate authorization.

## Prove the route

Use one throwaway item per tier, an env file naming each and a command that prints a marker only when its variable is set. With operator authorization, use fresh launched sessions of your configured tools on each workstation to verify these results. Static tests use stand-ins and do not access a real account or service.

1. Check that `command -v op` names the workspace's pinned link. A tier-one `op run` needs no phone prompt. Check the variable is resolved and `OP_SERVICE_ACCOUNT_TOKEN` is absent before printing a fixed success marker. Never print either value.
2. A plain tier-two `op run` exits 1. Under `op tier-two` the phone shows the references, the command, the reason, the host and the session. Check Approve, Deny, the 30-minute expiry and a second press.
3. In an isolated session with the approval endpoint unreachable before submission, check that the same tier-two command requests desktop access. A denial or a lost receipt must stop the command. Do not stop a live service for this check. Test the separate `op desktop` route only on operator order.
4. A device service call with the route's credential is refused.
5. The value-printing forms are refused in both spellings.

[Testing](testing.md) names the synthetic and native suites. Tests cannot prove real device delivery.
