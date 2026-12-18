# Adding a config section (for new crates and ports)

Read [decisions/config-per-crate.md](decisions/config-per-crate.md) first. A new or ported crate adopts the section pattern from its first PR; do not add a `const` for a value a user or operator could reasonably tune.

1. Ask of each constant: protocol, format version, security boundary, arch/lint ceiling, platform fact? Then it is a plain `const` (record why in a doc comment). Otherwise it is a tunable.
2. In the crate add `src/config.rs` with one struct, `#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]`, `#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]`, a hand-written `Default` holding the old constants as literals, and a doc comment on every field (it becomes the schema description and the reference doc).
3. Durations are `ob_units::Duration` (`30s`), sizes are `ob_units::ByteSize` (`64MiB`); counts are plain integers with a `minimum` (`#[schemars(range(min = 1))]`). Open sets are `Vec<Entry>` or `BTreeMap<String, Entry>`, never a field per item.
4. `impl Section for MyConfig { const NAME: &str = "<crate name without ob->"; const RELOAD: Reload = ..; const SCOPE: Scope = ..; }`. Anything that can loosen safety is `Scope::Root`.
5. Read it with `MyConfig::load(&effective_root_json)`; never parse YAML in the crate and never depend on `ob-config`.
6. Register it in `crates/ob/src/sections.rs` (`all()`), then `OB_CONFIG_BLESS=1 cargo test -p ob` (via `overbridge check`) to regenerate `config.sections.schema.json`, `config.sections.example.yml` and `docs/config-sections-reference.md`.
7. Test: `MyConfig::default()` equals the old constants (literals), plus one table-driven test of a bad value per validated field.
8. If the name matches a legacy hand-parsed block, follow the adoption rule in D2 instead.
