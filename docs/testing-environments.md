# Testing environments

## Workstation and CI boundaries

See [developer setup](../CONTRIBUTING.md#set-up) and the [command list](testing.md#which-command). Use the pinned compiler and host lockfile. Install Chromium before browser tests. Linux sandbox checks need working unprivileged user namespaces and bubblewrap. Never disable a guard to make a check pass.

Keep disposable directory sessions outside a Git checkout. Use an owned external temporary root if the caller points `TMPDIR` into a worktree. A shared ancestor such as `/tmp` can contain another session's configuration. Preserve the ancestor guard and leave those files alone.

## Flaky tests

Identify the first failing command and reproduce an unrelated failure on the clean merge base. For a transient host fault, correct the setup and repeat the affected check once. Keep both results. Stop on unknown cause or incomplete proof.

The [paid checks](testing-sessions.md#run-real-session-qa) use existing sign-ins and require authorization. Host installation, real device approval, live deployment and shared teardown are separate actions.
