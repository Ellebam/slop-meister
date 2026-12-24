# App Store Connect read action

`asc-read` is a [selected read action](service-actions.md) for one App Store Connect app. It reads builds with their "What to Test" texts, App Store versions and TestFlight feedback with screenshots. It runs with no approval, like the other reads, and it never writes.

## Forms and results

Run `ikarus action asc-read` with exactly one form.

| Form | Reads | `related` holds |
|---|---|---|
| `--builds` | Builds of the app | `preReleaseVersion`, `buildBetaDetail` and `betaBuildLocalizations` with the "What to Test" texts |
| `--feedback` | TestFlight feedback with screenshots | `build` and `tester` |
| `--releases` | App Store versions | `build` |

The command prints a receipt with `result_file`, a private JSON file. Its `data` is Apple's document and its `has_more` says whether Apple has another page. Each item in `data.data` gets `related` with the attributes and ID of each resource that belongs to it. This replaces Apple's `included` list. A resource is `null` when Apple says there is none and `"unavailable"` when the answer does not carry it. `betaBuildLocalizations` is a list with up to 50 texts for each build. The build number is `related.build.version` for feedback and releases, and `attributes.version` for builds.

## Key and item

The action authenticates with a Team API key that an Account Holder or Admin creates in App Store Connect under Users and Access, Integrations. Give it the Developer role, which can read tester feedback. Apple does not let anyone change a key's role later, so a larger need means a new key.

Store the key in one 1Password item in the vault that the profile's service account reads. The item holds the private key as PEM text, the Key ID and the Issuer ID. Keep the line breaks of the PEM text, because the provider passes it to OpenSSL unchanged.

## Profile

Each host that launches the planet holds `~/.config/slopmeister/access/<plot>/asc-read.json`, owned by the operator with mode `0600`. Admission refuses a declared action without its profile, so provision every such host before the declaration merges.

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

The provider signs a fresh ES256 token for each run, valid for ten minutes. `/usr/bin/openssl` reads the key from a pipe descriptor, so the key never lands in a file.

## Screenshots

A feedback read creates one private `0700` folder named `screenshots` inside its result folder. The folder stays only when the read succeeds and saved an image. A failed read removes the whole result folder. A read that is killed can leave its private folder. In a launched session it lies in the scratch folder and goes with the workspace. For a bot it lies in `/tmp`.

An image download carries no credentials, follows no redirect and makes exactly one HTTPS request to the bare host name, with no user part or port. The link travels to curl through a private pipe, never in its arguments. Its host must match an entry in `SCREENSHOT_HOSTS` in `crates/slop-secrets/src/action/read/asc.rs` exactly. It holds `tf-feedback.itunes.apple.com`, the host an authorized live feedback read showed. Add a host only after a live read shows that Apple uses it. The provider stops reading at 8 MiB per image and 64 MiB per read, even when the server sends no length. Refused and failed downloads count too. It saves PNG and JPEG content only, under generated names with mode `0600`. The first bytes decide the type, not the name or the header.

Each entry in `attributes.screenshots` holds `width`, `height` and `saved`. A saved image adds its `path`. Any other image adds its `reason` and never fails the read. Apple's image link is left out, because it opens the image without a sign-in.

| Reason | Meaning |
|---|---|
| `URL_NOT_ALLOWED` | The link is missing or is not a plain HTTPS link |
| `HOST_NOT_ALLOWED` | The host is not in the list. `host` names it |
| `HTTP_<code>` | The server answered with this status instead of 200, for example a redirect |
| `NOT_AN_IMAGE` | The content is neither PNG nor JPEG |
| `RESPONSE_TOO_LARGE` | The image is over 8 MiB |
| `READ_LIMIT` | The 64 MiB of this read are used up, or the image is larger than what is left |
| `SEARCH_LIMIT` | The 100 requests of this read are used up |
| `ACTION_TIMEOUT` | The image took too long. It gets up to 25 seconds, and less near the end, because the last 60 seconds of the read are kept for the result |
| `NETWORK_OR_TLS_FAILED` | The connection failed |
| `OUTPUT_FILE_UNSAFE` | The image could not be written to disk |

## Limits

The [shared read limits](service-actions.md) apply. Each image request counts as one of the 100 requests. The action reads one page of each form, with `--limit` from 1 to 50, and reports `has_more` instead of following a next link. Without `--limit`, Apple's own page size applies. Builds and feedback are sorted newest first. Apple's App Store versions endpoint takes no sort, so releases keep Apple's order.
