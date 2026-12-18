# Changelog

## 2.0.0

Hard cut: every pre-rename name and migration path is removed. See [docs/MIGRATING-2.0.md](docs/MIGRATING-2.0.md) for each removed name and its replacement.

### Breaking changes

- Removed `WS_ROOT`, `WS_NAME`, `WS_SELF` and `WS_SESSION`; use `OVERBRIDGE_*`. A stale `WS_*` value with no replacement set makes the CLI exit with an error naming it.
- Removed the `ws` command, the `.ws` to `.overbridge` folder rename and the `just rust-*` recipe aliases.
- Removed the `overbridge hook` / `overbridge guard` (no subcommand) shim for workspaces scaffolded by an older build.
- Removed the renamed built-in review persona aliases, the closer of retired orchestration tabs and the reader of top caches that predate `branches`.
