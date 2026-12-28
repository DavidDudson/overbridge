+++
title = "Contributing"
weight = 1
+++

The repo is a Rust workspace. `just check` runs the local gates: the docs allow-list lint, the skills lint, the config contract, the mod specs and the Rust gates. CI also runs the GUI (`just rs-check` includes it), docs site (`just docs-check`) and Nix jobs.

- Run tests, lint and builds through `overbridge check <repo> -- <cmd>`, narrowest scope first: one spec or crate, then the project's target.
- `just rs-check` runs the Rust gates (format, clippy, docs, deny, machete, arch, tests). CI runs them as jobs or job steps behind the required check `ci-ok`.
- Area rules live in [`.agents/rules`](https://github.com/DavidDudson/overbridge/tree/main/.agents/rules), each scoped by path. When you change an area's contract, update its rule in the same PR.
- Keep code generic: repo names, ports and URLs belong in config.
- A `feat` PR needs a docs change, a `changelog/<slug>.md` entry and a [demo](@/docs/guides/demos.md) named in the entry's `media`. With nothing a user can see, say `Not user-facing: <reason>` in the PR body. `fix` and `perf` PRs are exempt.
- A breaking PR needs an entry with `breaking = true` and a migration guide in its `docs` field, or `Migration: no action needed` in the PR body. CI reads the body again when you re-run the `lint / docs` job.
- Do not add decision records, ADRs or architecture notes. A decision goes in the GitHub issue; a binding rule goes in `.agents/rules`.
- A CLI command agents call needs rows in `proto/native-tools.json` and `proto/mcp-tools.json`, and the regenerated tool list.

## This site

`just docs` builds it, `just docs-serve` serves it with reload, and `just docs-check` is the CI gate. Pages generated from code are rebuilt on every build. The site adds no TypeScript or JavaScript build.

Crates are under [`crates/`](https://github.com/DavidDudson/overbridge/tree/main/crates); the style guide is [`docs/rust-style.md`](https://github.com/DavidDudson/overbridge/blob/main/docs/rust-style.md).
