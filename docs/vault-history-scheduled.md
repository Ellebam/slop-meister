# Scheduled vault history

[Vault history](vault-version-control.md) · [All documentation](README.md)

## Scheduled history

The `slop-cellar` job runs `slop cellar sweep --kind scheduled`. It snapshots notes and updates the recovery bundle. Check the installed service with `ikarus node units --check`. The [job definition](../crates/slop-cellar/src/api.rs) owns the schedule. Keep the lock and external repository out of synced folders and the bundle out of the vault.

## When the job stops

Run `ikarus doctor` and `ikarus cellar status`. Check paths, ownership, the last successful commit and the age of the recovery bundle. Retry a busy lease later. Never remove another process's lock or stage another writer's edits. Preserve both sides of any sync conflict. See [recovery](vault-version-control.md#recover-after-loss).
