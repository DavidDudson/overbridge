# Migrating to 2.0

2.0 is a hard cut: no deprecation period, no aliases, no fallbacks for old installs. Everything below stopped working.

## Environment variables

`OVERBRIDGE_*` is the only prefix. A `WS_*` variable that is set while its replacement is not makes the CLI exit 1 with `WS_NAME was removed in 2.0, use OVERBRIDGE_NAME`.

| Removed | Use |
| --- | --- |
| `WS_ROOT` | `OVERBRIDGE_ROOT` |
| `WS_NAME` | `OVERBRIDGE_NAME` |
| `WS_SELF` | `OVERBRIDGE_SELF` |
| `WS_SESSION` | `OVERBRIDGE_SESSION` |

## Names and paths

| Removed | Use |
| --- | --- |
| the `ws` command (npm bin, nix `bin/ws`) | `overbridge` |
| `<root>/.ws/`, renamed automatically before | `<root>/.overbridge/`: rename it by hand once (`mv .ws .overbridge`); with both present only `.overbridge` is read |
| `just rust-test`, `rust-fmt`, `rust-lint`, `rust-deny`, `rust-check` | `just rs-test`, `rs-fmt`, `rs-clippy`, `rs-deny`, `rs-check` |

## Hooks

`overbridge hook` and `overbridge guard` with no subcommand are gone. A workspace whose `settings.json` still calls them had its hooks answered by a notice; now the call fails. Relaunch the workspace so its scaffold writes `ob-hook`.

## Review personas

The built-in persona names that were merged no longer resolve. `review.personas` naming one fails with `review.personas names no persona`; one in `review.exclude` or an addendum's `extends` matches nothing.

| Removed | Use |
| --- | --- |
| `comments`, `naming`, `typing` | `readability` |
| `code-quality`, `architecture` | `structure` |
| `error-handling`, `async-state`, `resilience` | `failure-paths` |
| `test-design` | `tests` |
| `a11y` | `ui` |
| `pr-size` | none (`review plan` sizes the panel) |
| `shell`, `api-design`, `integration-test` | none (dropped: no findings in 14 days; `code-review` and `tests` still see the code) |

## Sidebar and caches

- Tabs `@checks`, `@frozen` and `@reviews` that an older build opened are no longer closed for you; close them with your multiplexer.
- A top cache written before `branches` was recorded is no longer trusted: its merged/open-PR facts are dropped until the next refresh.

## Kept on purpose

- `OVERBRIDGE_TS`: `ob` still runs the TypeScript CLI for commands not yet ported.
- State `version: 1`, the config `version: 1` and the GUI `schemaVersion`: they are the current formats, not legacy ones.
- The `x-overbridge-client-start` header, so a 2.0 client can still replace a running 1.x server.
