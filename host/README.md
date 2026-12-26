# Linux host services

The Rust program `slop` runs three services on a Linux computer. They are the decision board where you answer agent questions, Holodeck for private pages and the Star Map for the live view of your agents. You provide the server, the service accounts and, for approvals on your phone, Home Assistant. Your host administrator keeps accounts, private settings and backups.

## Check without deployment

Use the [pinned Node version](.node-version) and the repository's Rust toolchain. The test suite uses Chromium and local services with synthetic data.

```sh
npm --prefix host ci --ignore-scripts
(cd host && npx --no-install playwright install chromium)
task host:test
```

The [browser tests](ikarus/docs/test-guide.md) exercise the Rust viewer and board. The approval tests verify the Rust client. These checks do not prove phone delivery or a running host's access controls.

## Home Assistant and private HTTPS

Expose services only through the intended private HTTPS routes. Keep raw backends on loopback or private sockets. Refuse public Funnel and conflicting handlers. Preserve unrelated routes. Trust only the verified proxy peer. The [example policy](tailnet-policy.example.json) covers HTTPS access, with separate rules needed for SSH.

## Home Assistant approval route

Follow the [short agent setup guide](approval.md). Use the existing managed Home Assistant service. Workstations use the [two-tier client](../docs/1password-access.md).

## Decision board

Use the [board guide](../docs/board.md) for a local board. For a remote board, run `ikarus serve board --config FILE` as a dedicated account. Give the service a private store, separate agent and web sockets, the expected agent and proxy user IDs, the operator login and the exact origins of the board and the Star Map. Keep device identities and private settings outside Git. Only the trusted proxy may set identity headers. Run `ikarus serve board-notify` under the account that sends notices. Verify a test answer from each permitted device and check that another login cannot read or change it.

<a id="grove-operation-and-recovery"></a>

## Holodeck operation and recovery

[Agent hosts](../docs/agent-hosts.md#holodeck) describes page publication. Run `ikarus serve holodeck --config FILE` with the HTTPS base URL and a read-only page directory. Keep the publisher separate from the viewer. Check that a published page loads, its parent path returns 404 and a viewer cannot change the page.

## The Star Map

Follow the [local viewer and collector guide](ikarus/README.md#try-the-rust-viewer-locally). Configure each sender with its own restricted SSH key. Give the viewer read-only access to snapshots. Check the latest snapshot on each machine and test [Decisions](ikarus/README.md#decisions) through the private origin.

For recovery, restore the previous verified release and its matching configuration. In 1.1.0 and older, the command is `slop`. Preserve stores, pages, keys and registrations. Test the service privately before restoring traffic.
