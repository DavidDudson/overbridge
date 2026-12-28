---
paths:
  - "crates/ob-migrate/**"
  - "crates/ob-mods/src/upgrade.rs"
  - "crates/ob-mods/src/release.rs"
---

- Change the shape of a user's config, workspace state or generated files only with a migration: one row at the end of `MIGRATIONS` in `crates/ob-migrate/src/registry.rs`, with a guide URL: a page under `https://daviddudson.github.io/overbridge/migrations/`, written in `site/content/migrations`. Never reorder, rename or delete a row.
- A `plan` only reads. It returns `Change`s (`Write`, `Remove`, `Manual`) and never writes, so `--dry-run` and rollback hold.
- Plan nothing for data already migrated: an interrupted run applies the migration again.
- A migration for a breaking change behind `ob_proc::next_major` sets `gated: true`, so it neither runs nor is recorded while the gate is off. The change that removes the gate sets it to `false`.
- An `ob` command with a terminal and no agent applies pending migrations first (`ob_migrate::auto`; `ob::migrates_first` names the exceptions). Keep it to one file read when nothing is pending, never run it from a hook, and never let it record a migration that has a `Manual` step.
- `upgrade` runs `migrate` as the newly installed binary, never in process.
- Do not add `ob-migrate` to anything `ob hook` or `guard --record` loads.
- Keep agents to `--dry-run`: add no `migrate` row to `proto/native-tools.json` or `proto/mcp-tools.json`.
- `upgrade` replaces the parts listed in `release.rs` `PARTS`. Keep it and `OPTIONAL` together equal to what `release.yml` packs.
