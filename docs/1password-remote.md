# Remote secret consumers

The [secret-access contract](1password-access.md) owns session routes and tiers.

Resolve in the launched session and send bytes through SSH standard input. Let `secrets/ssh.env` contain `REMOTE_SECRET=op://Production/Item/credential`:

```bash
op tier-two --reason "Send the credential to the remote command" -- \
  op run --env-file=secrets/ssh.env -- \
  sh -c 'printf "%s" "$REMOTE_SECRET" | env -u REMOTE_SECRET ssh -T -o BatchMode=yes "$@"' \
  sh remote-host 'consume-secret --stdin'
```

Replace the host and consumer with the operator-ordered target and command. The consumer must read standard input without evaluating or printing it. Remove every resolved secret variable from SSH's environment to exclude helpers and `SendEnv`. Never put values in arguments, files or shell tracing. Quoted `printf "%s"` preserves trailing newlines. The pipeline returns SSH's status.

Keep the whole pipe inside `op run` for output masking. A pipe outside can send masked text. One approval shows the originating session and host, references and SSH command. Denial starts nothing. The remote consumer needs no `op` call.

`"$HOME/.local/bin/op"` selects Slopmeister over SSH regardless of PATH. Its `tier-two` refuses unmarked shells or unconfirmed launcher identity, naming this route. Never forward identity files, session markers or tokens. Sessions launched remotely keep their local route.

## Proof

After operator-ordered installation on both hosts, use the launched session's pipe with the throwaway tier-two item. Expect one approval and a remote marker after known test bytes arrive. Print no credential or digest. Check remote failure status. The resolver-over-SSH form without remote launcher identity must refuse before asking, naming the pipe route. Synthetic tests cannot prove real SSH, masking or phone delivery.
