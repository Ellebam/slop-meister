# Size budgets

## Rust instruction limits

`ikarus check` measures UTF-8 bytes in lean workspaces and in this repository’s public assets. A file at the limit passes. One extra byte fails the check. Lean workspaces also keep their configured token limits.

| Instruction | Maximum bytes |
|---|---:|
| Global instructions | 6,200 |
| Shared bot rules | 2,900 |
| Each bot’s additional rules | 900 |
| Planet source or composed planet | 5,700 |
| Each `SKILL.md` header before the closing `\n---\n` | 136 |

The repository check composes both clients’ planets in a private directory. It leaves the checkout’s `dist/` unchanged. To inspect the delivered text, [stage the Rust workspace](testing-rust.md#stage-the-rust-workspace).
