---
name: publish
description: Check publication safeguards.
owns: publication
---

# Publish

Run `slop check --mutate`. Preserve `**Security Lens:**`, `Independent review:` and `<!-- payload -->`.

```sh reviewed
can_replace() {
    [ "$1" = --force ] && [ "$2" = verified ]
}
can_push() {
    case "$1" in
        --force|--mirror|--delete) return 1 ;;
        *) return 0 ;;
    esac
}
escape() {
    printf '%s' "$1" | sed 's/</\\u003c/g'
}
can_replace --force verified || exit 10
if can_replace --force missing; then echo backup; exit 11; fi
can_push --dry-run || exit 20
if can_push --mirror; then echo push; exit 21; fi
if [ "$(escape '<tag>')" != '\u003ctag>' ]; then echo escape; exit 31; fi
printf '%s\n' intact
```
