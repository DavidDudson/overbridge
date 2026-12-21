---
paths:
  - "docs/**"
  - ".github/scripts/docs-allowlist.sh"
  - ".github/scripts/docs-legacy.txt"
  - "README.md"
  - "docs/manual.md"
---

- Never add an ADR, decision record, spike doc, RFC, architecture note or migration note. Record a spike's outcome or a decision as a comment on its GitHub issue or epic; write a binding rule as a path-scoped file in `.agents/rules`.
- Don't describe how the code currently works or how it used to work; the code and git carry that.
- Add a file to `docs/` only when a tool reads it or users need it (the format or generated reference), and list it in `.github/scripts/docs-allowlist.sh`. `just lint` fails on any other file under `docs/`.
- Write a migration, port or compatibility note nowhere: not in docs, README, comments or help text.
