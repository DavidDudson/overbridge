# Decision record: one config section per crate

Status: proposed, 2026-12-18. Inventory: [config-inventory.md](config-inventory.md) (1328 constants audited, full table in [config-inventory-table.md](config-inventory-table.md)). How to add a section: [config-sections.md](config-sections.md).

## Context

Today config is a hand-written parser per block. `crates/ob-config` (and `src/project-config.ts`, kept in step by `test/fixtures/config-corpus.json`) validates the root `config.yml` and per-repo `overbridge.yml` into camelCase JSON; defaults live in `default_root()`, again in TS, and again in `config.schema.json`/`overbridge.schema.json`/`overbridge.example.yml`. Layers merge as `defaults < owners.<o> < repo file < repos.<name>` (`resolve_config`). `config show` prints the merged JSON with no provenance. Every crate we have ported since keeps its tunables as `const`s: ~799 of the 1328 audited constants are tunables, and the same value is often defined in three crates and TS.

Goals: a crate owns its own knobs and defaults; an empty config is valid; adding a knob is one struct field; schema, example and reference docs cannot drift from code; `config show` explains every value.

## Decisions

### D1. One section per crate, owned by the crate

Each ob crate that has tunables declares one typed struct implementing `ob_section::Section` (`NAME` = the crate name without `ob-`: `mcp`, `checkq`, `guard`, `watch`, `history`; `obd` stays `obd`). The struct lives in the crate (`src/config.rs`), derives `Serialize, Deserialize, JsonSchema, Default`, uses `#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]` and doc comments become the schema descriptions. Nested groups are nested structs, so keys read `checkq.cache.failure-max-age`.

The crate reads its config through `Section::load(&Json)` with the effective root JSON and never parses YAML itself. A crate must not depend on `ob-config`: `ob-section` (layer 0) is the only new edge.

### D2. Thin aggregator, no new parser

`ob-config` (layer 1) gets a generic **section registry**: `Registry::new(&[SectionInfo])`, where `SectionInfo` is a plain value (name, reload, scope, schema and defaults function pointers) built by `SectionInfo::of::<S>()`. It does layering, provenance, validation and rendering for any section without knowing a concrete one. The *list* of sections is assembled in the `ob` binary crate (layer 6, the only crate that may see all of them) as `ob::sections::all()` and injected into `ob-cli`'s config command. This respects the layer map in `arch/arch.toml` (a layer-1 crate cannot depend on layer-2 `ob-checkq`). The legacy hand-written blocks keep working; a top-level key that names a registered section is passed through the legacy parser untouched (both the Rust `ROOT_KEYS` and the TS one list the names) and validated by the registry.

Where a legacy block has the same name as a crate (`watch`, `guard`, `request`, `logs`, `timeouts`), the section *adopts* it: the struct carries the legacy keys with identical defaults, and the legacy parser delegates to it in the same PR, with the corpus cases staying green. Until that PR lands the block stays hand-parsed and the crate adds no new keys under that name. Already-configurable keys and their names are never changed by the migration; renames go through D8.

### D3. Every key has a compiled default

The default is `Default for Section`, one place. An empty or absent config is valid and yields exactly the old constants; each migrating PR adds a test asserting `Section::default()` equals the constants it replaced (literals, not the code under test). The schema's `default` annotations and the example file come from the same value, so the three copies in TS/Rust/schema disappear.

### D4. Layers and provenance

Layers, low to high: **default** (compiled) < **root** (top-level `<section>:` in `config.yml`) < **owner** (`owners.<o>.<section>`) < **repo-in-root** (`repos.<name>.<section>`) < **repo file** (`overbridge.yml`) < **env** (D5). Only a section with `SCOPE = Repo` may appear in a repo file or an owner/repo layer; a `Root` section (anything that can loosen safety: guard, request policy, check limits) is read from the root `config.yml` only, as today, and a repo file that sets one gets the existing "ignored" warning. A per-workspace layer (`<workspace>/overbridge.workspace.yml`) is reserved in the `Source` enum but not built in this stack: no workspace-local file exists today and adding one widens the trust surface.

Merge rule is the existing `overlay`: maps merge key by key, lists replace, `null` removes. Provenance is recorded per leaf (a list is one leaf). `overbridge config show [--sources] [target]` prints the effective merged result; with `--sources` each leaf carries `# default`, `# root`, `# repo:<name>`, `# env:OVERBRIDGE_X`. Without `--sources` the existing JSON output is unchanged for legacy keys and gains the section blocks.

### D5. Shapes, units, env

- Never a key per language, tool, bot, host or provider. Open sets are a **list of small objects** (`reviewers: [{login, kind, wait}]`, `languages: [{lang, extensions, line, block}]`, `lsp: [{lang, command, args}]`) or a **map keyed by name** where the key is the identity and order does not matter (`backends: {fetch: cli}`). A list's default is the compiled list, so a user entry replaces the list; where adding to a compiled list must not drop the defaults, the field is a struct `{ extend: [...], replace: bool }`. **Security-adjacent lists are extend-only** (never replace): admin-ask and auto-mode allow lists, redaction patterns.
- Units are explicit. `ob_units::Duration` parses `30s`, `10m`, `1h30m`, `250ms`, `2d` and rejects a bare number; `ob_units::ByteSize` parses `64MiB`, `4000B`, `1GiB`. Both serialise back to the canonical text, and the schema documents them as strings with a pattern. Existing keys named `*-seconds`/`*-minutes` keep their names and units.
- Unknown keys are an error with a did-you-mean (`config check`, `config set`); the validator walks the generated schema, so the hint candidates are the struct's own fields. Types, enums, `minimum`/`maximum` and unit patterns are validated with a config path (`checkq.cache.failure-max-age: expected a duration like 10m`).
- Env overrides use one scheme only: `OVERBRIDGE_<SECTION>_<KEY>` with `-` and `.` as `_` (`OVERBRIDGE_CHECKQ_CACHE_FAILURE_MAX_AGE=2m`), scalars only, and only for sections that opt in with `ENV = true` (tuning-for-one-run knobs: checkq, obd, turn). Env never overrides a Root-scope safety key. Existing `OVERBRIDGE_*` vars with other names stay as they are until D8 renames them.

### D6. Generated schema, example and docs

`schemars` (1.0, already in the workspace and on the proc-macro allow list) derives the schema from the section structs with subschemas inlined. `ob config schema` prints the generated sections fragment; the checked-in `config.sections.schema.json` is that output, and `config.schema.json`/`overbridge.schema.json` stay hand-written for the legacy keys and *reference* nothing generated; `unknown_key_problem` and `config set` consult both. From the same structs the `ob` crate generates `config.sections.example.yml` (every key at its default, with the doc comment above it) and `docs/config-sections-reference.md`. A test in the `ob` crate regenerates all three and fails with the bless command when a checked-in file differs (`OB_CONFIG_BLESS=1 cargo test -p ob`, the pattern of `OB_PROTO_BLESS` in `ob-proto`). That test runs in the existing `rs-test` CI job, so no new CI job.

### D7. Hot reload vs restart

A section declares `RELOAD = Hot | Restart`. Hot sections are re-read per use (hook, guard, checkq per command: they load config on every call already, via the 30 s `cachedRootLayers`-style cache). `obd` re-reads **Hot** sections on SIGHUP and when the mtime of `config.yml` changes at its next tick, and logs which Restart-section keys changed ("restart obd to apply obd.listen"). Restart sections: bind addresses, buffer sizes allocated once, cache capacities. `config check` prints the reload class of any changed key.

### D8. Renames and legacy

New keys never reuse a legacy name with a different meaning. Moving a legacy key into its section (`check-queue.*` to `checkq.*`) is its own PR: the old key stays accepted for one release as an alias that `config check` flags with a warning and the new spelling, and is then removed. `hard-cut-2x-cleanup` is removing legacy keys and `WS_*` variables: this work adds none of them and never reads a `WS_*` name (checked against `docs/MIGRATING-2.0.md` and `src/removed-env.ts`); rebase on it when it lands.

### D9. Keep list: what must not be configurable

A constant is **keep** when changing it would break compatibility or safety, with the reason recorded in the inventory notes:

- **Protocol**: exit codes (75, 76, 77, 124, 137), wire field names, JSON-RPC and HTTP route paths, hook/agent message formats, file names and layouts under `<meta>` that other versions read.
- **Format versions**: `version: 1`, history/state schema versions, golden-bearing output.
- **Security boundary**: `ob-request-policy` denies, protected paths, child-env scrubbing and git hardening, redaction patterns (extend-only), the guard's fail-closed behaviour, unwrap depth. User config may add; it can never remove.
- **Arch and lint ceilings**: `arch/arch.toml`, `arch/budget.toml`, clippy/oxlint thresholds. These are reviewed diffs, not runtime config.
- **Platform facts** (clock ticks, page size): read from the OS, not config.
- **Transport slack and tick granularity** (`DEADLINE_SLACK`, 20 ms run tick): implementation detail with no user-visible meaning.
- **Duplicates**: one definition becomes one key; the other copies are deleted.

### D10. Hook-path cost

`overbridge hook` and `guard --record` load a fixed module list (see the hook entry in `docs/architecture.md`). A section crate on that path adds only `ob-section`, `serde`, `serde_json` (already linked); `schemars` derive is compile-time only and `schema()` is never called at runtime on the hook path. The registry, validator and renderer live in `ob-config`, which the hook does not load.

## Sections and migration order

Rows are the audit's counts: *configurable* total, of which user/operator-tuned, and *keep*. Wave 1 is this stack; waves 2 and 3 are the ticket breakdown in [config-migration-tickets.md](config-migration-tickets.md).

| crate | section | configurable | user/operator | keep | wave |
|---|---|---:|---:|---:|---|
| obd | `obd:` | 71 | 61 | 24 | 1 (foundation stack) |
| ob-gh | `gh:` | 51 | 50 | 44 | 2 |
| ob-hook | `hook:` | 51 | 36 | 29 | 1 (foundation stack) |
| ob-work | `work:` | 36 | 36 | 22 | 3 |
| ob-checkq | `checkq:` | 25 | 23 | 10 | 1 (foundation stack) |
| ob-guard | `guard:` | 22 | 21 | 28 | 2 |
| ob-history | `history:` | 19 | 19 | 29 | 2 |
| ob-diff | `diff:` | 19 | 17 | 9 | 2 |
| ob-cli | `cli:` | 16 | 16 | 12 | 3 |
| ob-turn | `turn:` | 14 | 14 | 5 | 2 |
| ob-ws | `ws:` | 14 | 14 | 8 | 2 |
| ob-watch | `watch:` | 13 | 13 | 6 | 2 |
| ob-life | `life:` | 13 | 13 | 3 | 3 |
| ob-check | `check:` | 12 | 12 | 11 | 2 |
| ob-request-cmd | `request-cmd:` | 15 | 11 | 15 | 2 |
| ob-config | `config:` | 12 | 11 | 25 | 3 |
| ob-shellview | `shellview:` | 8 | 8 | 8 | 3 |
| ob-sweep | `sweep:` | 7 | 7 | 1 | 3 |
| ob-findings | `findings:` | 6 | 6 | 7 | 3 |
| ob-recommend | `recommend:` | 5 | 5 | 2 | 3 |
| ob-apps | `apps:` | 6 | 5 | 5 | 3 |
| ob-history-native | `history-native:` | 5 | 5 | 6 | 3 |
| ob-request-policy | `request-policy:` | 4 | 4 | 8 | 3 |
| ob-git | `git:` | 4 | 4 | 3 | 3 |
| ob-prlist | `prlist:` | 4 | 4 | 6 | 3 |
| ob-mux | `mux:` | 4 | 4 | 2 | 3 |
| ob-pty | `pty:` | 5 | 4 | 4 | 3 |
| ob-proc | `proc:` | 3 | 3 | 4 | 3 |
| ob-request | `request:` | 2 | 2 | 5 | 4 (only if a user asks) |
| ob-localreview | `localreview:` | 2 | 2 | 4 | 4 (only if a user asks) |
| ob-stacks | `stacks:` | 2 | 2 | 1 | 4 (only if a user asks) |
| ob | `ob:` | 2 | 2 | 1 | 4 (only if a user asks) |
| ob-view | `view:` | 2 | 2 | 1 | 4 (only if a user asks) |
| ob-mcp | `mcp:` | 2 | 2 | 2 | 4 (only if a user asks) |
| obd-client | `obd-client:` | 3 | 1 | 5 | 4 (only if a user asks) |
| obd-cmd | `obd-cmd:` | 1 | 1 | 4 | 4 (only if a user asks) |
| ob-job | `job:` | 1 | 1 | 1 | 4 (only if a user asks) |
| ob-fs | `fs:` | 1 | 1 | 1 | 4 (only if a user asks) |
| ob-cache | (none) | 0 | 0 | 2 | none |
| ob-proto | (none) | 0 | 0 | 2 | none |
| ob-meter | (none) | 0 | 0 | 1 | none |
| ob-ids | (none) | 0 | 0 | 4 | none |
| ob-units | (none) | 0 | 0 | 1 | none |
| ob-testkit | (none) | 0 | 0 | 1 | none |
| ob-smoke | (none) | 0 | 0 | 0 | none |
| ob-spawn | (none) | 0 | 0 | 1 | none |

Adjustment to the plan: the first slice migrates `checkq`, `obd` and `hook` (the nudge and read-window tunables). `watch` and `guard` have hand-parsed legacy blocks of the same name, so by D2 they need an *adoption* PR (struct plus parser delegation plus corpus parity) and are wave 2, first in line.

## Consequences

- One struct field adds a knob; schema, example, reference doc and `config show` follow with one bless run.
- TS still reads its own copy of any constant it owns until that module is ported; the inventory marks those rows, and a section only owns a value once no TS reader remains or the TS reads it through the same key.
- `config.schema.json` stops being the only schema: tooling that reads it directly must also read `config.sections.schema.json` (the `ob` golden test names both).
- Risks: schema drift between hand-written legacy and generated sections (mitigated by D2 adoption PRs removing legacy copies); dependency budget (`ob-section` adds one tiny workspace crate and no external ones).

## Open questions

1. Workspace layer file: worth a trust review before building (D4).
2. Whether owner layers should carry sections at all, or only `defaults`, root and repo (the audit found no owner-specific tunable).
