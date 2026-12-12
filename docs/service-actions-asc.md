# App Store Connect read action

`asc-read` is a [selected read action](service-actions.md) for one App Store Connect app. It reads builds with their "What to Test" texts, App Store versions and TestFlight feedback with screenshots. It runs with no approval, like the other reads, and it never writes. `src/service-actions/instructions.md` owns the forms and results, delivered read-only into each worker's `service-actions/instructions.md` alongside the compact summary in `AGENTS.md` and `CLAUDE.md`.

## Key and item

The action authenticates with a Team API key that an Account Holder or Admin creates in App Store Connect under Users and Access, Integrations. Give it the Developer role, which can read tester feedback. Apple does not let anyone change a key's role later, so a larger need means a new key.

Store the key in one 1Password item in the vault that the profile's service account reads. The item holds the private key as PEM text, the Key ID and the Issuer ID. The provider accepts the PEM with any line breaks or spaces between its `BEGIN` and `END` lines, so a pasted note field works.

## Profile

Each host that launches the plot holds `~/.config/slopmeister/access/<plot>/asc-read.json`, owned by the operator with mode `0600`. Admission refuses a declared action without its profile, so provision every such host before the declaration merges.

```json
{
  "action": "asc-read",
  "plot": "example",
  "account_id": "AAAAAAAAAAAAAAAAAAAAAAAAAA",
  "vault_id": "bbbbbbbbbbbbbbbbbbbbbbbbbb",
  "vault_name": "Automation",
  "token_file": "/Users/operator/.config/slopmeister/credentials/slopmeister.env",
  "key_ref": "op://Automation/ASC_KEY/notesPlain",
  "key_id_ref": "op://Automation/ASC_KEY/key_id",
  "issuer_ref": "op://Automation/ASC_KEY/issuer_id",
  "app_id": "1234567890"
}
```

The profile has no `origin` and no `expected_user`. The code fixes the origin to `https://api.appstoreconnect.apple.com`, so no profile value can send the signed token elsewhere. The numeric `app_id` is the identity check. Every read first requests that app and refuses with `IDENTITY_MISMATCH` when App Store Connect returns another one. The three references must point into the profile's vault.

## Signing

The provider signs a fresh ES256 token for each run, valid for ten minutes. `/usr/bin/openssl` reads the key from a pipe descriptor, so the key never lands in a file. Admission proves that OpenSSL can sign this way with a new throwaway key before `op` resolves any reference. A host that cannot do it fails with `LOCAL_PREREQUISITE_MISSING` and names the capability.

## Screenshots

The entry creates one private `0700` folder inside the read's result folder for each read. It keeps that folder only after a successful read that saved an image, and removes it after a failure or cancellation.

An image download carries no credentials, follows no redirect and makes exactly one HTTPS request to the bare host name, with no user part or port. The link travels to curl through a private pipe, never in its arguments. Its host must match an entry in `SCREENSHOT_HOSTS` in `slopmeister/session/service_actions/asc.py` exactly. It holds `tf-feedback.itunes.apple.com`, the host an authorized live feedback read showed. Any other host reports `HOST_NOT_ALLOWED` with its host. Add a host only after a live read shows that Apple uses it. The provider stops reading at 8 MiB per image and 64 MiB per read, even when the server sends no length. It saves PNG and JPEG content only, under generated names with mode `0600`.

## Limits

The [shared read limits](service-actions.md) apply. Each saved image counts as one of the 100 requests. The action reads one page of each form, with `--limit` from 1 to 50, and reports `has_more` instead of following a next link. Builds and feedback are sorted newest first. Apple's App Store versions endpoint takes no sort, so releases keep Apple's order.
