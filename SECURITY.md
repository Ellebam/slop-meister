# Security

Report security problems through the [private report form](https://github.com/Ellebam/slop-meister/security/advisories/new). Do not open an issue, because issues are public. The form needs a GitHub account. Only you and the project maintainers see the report until publication. There is no fixed time for an answer.

Include the version from `slop --version`, your computer, the steps to repeat the problem, and what an attacker could do. Use made-up passwords and tokens, never real ones.

Security problems include these examples.

- A blocked command gets through.
- A password or token shows up in output, a log, or a file.
- `slop update` accepts a build that the project did not sign, without `--allow-unsigned`.

`slop` starts coding agents. By default they run commands with your user rights and do not ask each time. `slop` blocks some commands. That is how it works on purpose. See [docs/permissions.md](docs/permissions.md). Anthropic and OpenAI can receive parts of your code. Google can receive them only if you [add its optional agy agent](docs/agy.md).

Fixes go into the next release. Older versions get no separate fixes. Find the [newest release](https://github.com/Ellebam/slop-meister/releases/latest) on GitHub.
