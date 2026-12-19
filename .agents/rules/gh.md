---
paths:
  - "src/gh-bulk*.ts"
  - "crates/ob-hook/src/gh.rs"
  - "crates/ob-guard/src/gh_nudge.rs"
  - "crates/ob-work/src/gh.rs"
  - "crates/ob-gh/**"
  - "src/pr-context*.ts"
  - "crates/ob-work/src/pr_context.rs"
  - "crates/ob-work/src/pr_status.rs"
  - "crates/ob-gh/src/context.rs"
---

- Read GitHub in bulk through the server's `GhBulk` store; one query per repo per window. Keep immutable items (merged, closed) cached for good.
- Call `POST /gh/invalidate` after any `gh` write or push (`crates/ob-hook/src/gh.rs`).
- Add a bulk field to the fragments in `gh-bulk.ts`, `mapItem` and `ITEM_FIELDS`.
- Keep `config.schema.json` and the README's Bulk GitHub reads section in step with `GhBulkConfig`.

- Route a new GitHub read through `GhClient`, never a `gh` spawn. `connect` is the only `gh` spawn (`gh auth token`).
- Send every request through the `RateGate`: replies feed it and a paused gate refuses before sending.
- Do not add octocrab. Reads need raw reply bodies, the `ETag` and `X-Poll-Interval` headers and the gate on every call.
- Tests use the loopback stub in `src/testkit.rs` or a scripted `GraphQl`, never the network. Inject the clock.
- The JSON fixtures under `crates/ob-gh/tests/fixtures/` are the source of truth: edit them by hand and change code to match. Never regenerate them from the code under test.
- Keep list rows as `serde_json::Value` built key by key in a fixed order and omitted when empty. Row tests compare serialized text, so key order counts.
- `PrContext` bundle files in `<meta>/pr-context` are layout version 2. Bump the version when the shape changes. Write them atomically at 0600.
- `failing_checks` in `gates.rs` is duplicated in `ob-watch` because `ob-watch` depends on this crate. Change both together.
- A gate pattern comes from the caller (`gate_rows` takes a closure). Do not read the root config here.
- `GhBulk` evicts by insertion order and spares immutable entries. `fresh` reads pass `forced` to the transport.
- The `regex` crate has no look-ahead: `mentions_user` stays a hand-written matcher.
- Keep `failing_checks`, `classify` and the other pure pieces free of I/O. Inject `Git` and `ContextDeps`.

- Bump `CONTEXT_VERSION` when the bundle shape changes; never read a bundle file of another version.
- Add a bundle field to `PrContext`, `parseContext`, `view_of` and `render_context`, then to the README section, and to `statusOf` when `pr status` shows it.
- Mark bundles dirty on `POST /gh/invalidate`. Serve a held bundle as stale on a pause or failed read.
- Make `pr status` print one JSON line and exit 0.
