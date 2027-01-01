//! The section registry over a sample section: layering with provenance, validation with did-you-mean,
//! environment overrides, and the generated schema. Expected texts are literals.

use ob_config::{
    Layer, Registry, Source, layers_for, load_section, parse_yaml, resolve_config, root_layers_from,
};
use ob_section::{Reload, Scope, Section, SectionInfo};
use ob_units::{ByteSize, Bytes, Duration, Millis};
use pretty_assertions::assert_eq;
use rstest::rstest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A repo-scoped sample section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
struct Sample {
    /// How long a failure is replayed.
    failure_max_age: Duration,
    /// How much output to keep.
    keep: ByteSize,
    /// The attempts before giving up.
    #[schemars(range(min = 1, max = 9))]
    retries: u32,
    /// Names to skip.
    skip: Vec<String>,
    /// Limits for one group.
    cache: Cache,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
struct Cache {
    /// Entries kept.
    max_entries: u32,
}

impl Default for Cache {
    fn default() -> Self {
        Self { max_entries: 500 }
    }
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            failure_max_age: Duration::from(Millis::from(600_000)),
            keep: ByteSize::from(Bytes::from(67_108_864)),
            retries: 3,
            skip: vec!["a".into()],
            cache: Cache::default(),
        }
    }
}

impl Section for Sample {
    const NAME: &'static str = "sample";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Repo;
    const ENV: bool = true;
}

/// A root-only sample section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
struct Locked {
    /// A switch.
    on: bool,
}

impl Section for Locked {
    const NAME: &'static str = "locked";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Root;
}

/// A sample section the root file sets per repo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
struct RootPerRepo {
    /// A switch.
    on: bool,
}

impl Section for RootPerRepo {
    const NAME: &'static str = "per-repo";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::RootPerRepo;
}

#[test]
fn a_per_repo_root_section_takes_the_root_repos_entry_and_never_a_repo_file() {
    let registry = Registry::new(&[SectionInfo::of::<RootPerRepo>()]);
    let root = json!({ "repos": { "web": { "per-repo": { "on": true } } } });
    let file = json!({ "per-repo": { "on": false } });
    let layers = layers_for(Some(&root), None, Some("web"), Some(&file));

    assert_eq!(
        registry.effective(&layers).value()["per-repo"]["on"],
        json!(true)
    );
    assert_eq!(
        registry.problems(&layers),
        vec![
            "per-repo: only the root config.yml sets this section. It is ignored in repo-file"
                .to_owned()
        ]
    );
}

#[test]
fn a_resolved_config_drops_a_repo_files_release_block() {
    let root = parse_yaml(
        "repos:\n  web:\n    release:\n      start: push-tag\n",
        "config.yml",
    )
    .unwrap_or_default();
    let layers = root_layers_from(
        Some(&root),
        "config.yml",
        ob_provider_all::PROVIDERS.vocabulary(),
    )
    .expect("root layers");
    let repo = parse_yaml("release:\n  workflow: evil.yml\n", "overbridge.yml").unwrap_or_default();

    let got = resolve_config(Some(&repo), Some("web"), "overbridge.yml", &layers, None)
        .expect("resolves");

    assert_eq!(got["release"], json!({ "start": "push-tag" }));
}

#[test]
fn a_resolved_config_drops_a_repo_files_schedules() {
    let layers = root_layers_from(None, "config.yml", ob_provider_all::PROVIDERS.vocabulary())
        .expect("root layers");
    let repo = parse_yaml("schedules:\n  time-zone: Europe/London\n", "overbridge.yml")
        .unwrap_or_default();

    let got = resolve_config(Some(&repo), Some("web"), "overbridge.yml", &layers, None)
        .expect("resolves");

    assert_eq!(got.get("schedules"), None);
}

fn registry() -> Registry {
    Registry::new(&[SectionInfo::of::<Sample>(), SectionInfo::of::<Locked>()])
}

const fn layer(source: Source, value: Value) -> Layer {
    Layer { source, value }
}

#[test]
fn an_empty_config_shows_every_default_with_its_source() {
    let shown = registry().effective(&[]).render_sources();

    assert_eq!(
        shown,
        "sample.failure-max-age: 10m  # default\n\
         sample.keep: 64MiB  # default\n\
         sample.retries: 3  # default\n\
         sample.skip: [\"a\"]  # default\n\
         sample.cache.max-entries: 500  # default\n\
         locked.on: false  # default\n"
    );
}

#[test]
fn layers_override_by_key_and_record_the_winner() {
    let root = json!({
        "sample": { "retries": 5, "cache": { "max-entries": 10 } },
        "owners": { "acme": { "sample": { "retries": 6 } } },
        "repos": { "web": { "sample": { "skip": ["x", "y"] } } },
    });
    let file = json!({ "sample": { "keep": "1GiB" } });
    let layers = layers_for(Some(&root), Some("acme"), Some("web"), Some(&file));
    let got = registry().effective(&layers);

    assert_eq!(
        got.source_of("sample.retries"),
        Some(&Source::Owner("acme".into()))
    );
    assert_eq!(
        got.source_of("sample.cache.max-entries"),
        Some(&Source::Root)
    );
    assert_eq!(
        got.source_of("sample.skip"),
        Some(&Source::Repo("web".into()))
    );
    assert_eq!(got.source_of("sample.keep"), Some(&Source::RepoFile));
    assert_eq!(
        got.source_of("sample.failure-max-age"),
        Some(&Source::Default)
    );
    assert_eq!(got.value()["sample"]["skip"], json!(["x", "y"]));

    let loaded: Sample = load_section(&layers).unwrap();
    assert_eq!(loaded.retries, 6);
    assert_eq!(loaded.cache.max_entries, 10);
    assert_eq!(loaded.keep.to_string(), "1GiB");
}

#[test]
fn a_root_only_section_ignores_a_repo_file() {
    let root = json!({ "locked": { "on": true } });
    let file = json!({ "locked": { "on": false } });
    let layers = layers_for(Some(&root), None, None, Some(&file));
    let got = registry().effective(&layers);

    assert_eq!(got.value()["locked"]["on"], json!(true));
    assert_eq!(
        registry().problems(&layers),
        vec![
            "locked: only the root config.yml sets this section. It is ignored in repo-file"
                .to_owned()
        ]
    );
}

#[rstest]
#[case::typo(json!({ "sample": { "retrys": 2 } }), "sample.retrys: unknown key, did you mean 'retries'? (root)")]
#[case::nested_typo(json!({ "sample": { "cache": { "max-entrys": 2 } } }), "sample.cache.max-entrys: unknown key, did you mean 'max-entries'? (root)")]
#[case::bare_duration(json!({ "sample": { "failure-max-age": 30 } }), "sample.failure-max-age: expected a string such as 30s, got number (root)")]
#[case::bad_unit(json!({ "sample": { "failure-max-age": "30x" } }), "sample.failure-max-age: \"30x\" is not valid (write it like 30s) (root)")]
#[case::too_big(json!({ "sample": { "retries": 12 } }), "sample.retries: 12 is above the maximum 9 (root)")]
#[case::wrong_type(json!({ "sample": { "skip": "a" } }), "sample.skip: expected array, got string (root)")]
#[case::not_a_mapping(json!({ "sample": 3 }), "sample: expected a mapping")]
fn a_bad_value_is_reported_with_its_path(#[case] root: Value, #[case] want: &str) {
    let problems = registry().problems(&[layer(Source::Root, root)]);

    assert_eq!(problems, vec![want.to_owned()]);
}

#[test]
fn a_clean_config_has_no_problems() {
    let root = json!({ "sample": { "failure-max-age": "2m", "skip": [], "cache": {} }, "locked": { "on": true } });

    assert_eq!(
        registry().problems(&[layer(Source::Root, root)]),
        Vec::<String>::new()
    );
}

#[test]
fn env_overrides_scalars_of_opted_in_sections_only() {
    let vars = |name: &str| match name {
        "OVERBRIDGE_SAMPLE_CACHE_MAX_ENTRIES" => Some("7".to_owned()),
        "OVERBRIDGE_SAMPLE_FAILURE_MAX_AGE" => Some("2m".to_owned()),
        "OVERBRIDGE_LOCKED_ON" => Some("true".to_owned()),
        _ => None,
    };
    let layers = registry().env_layers(&vars);
    let got = registry().effective(&layers);

    assert_eq!(got.value()["sample"]["cache"]["max-entries"], json!(7));
    assert_eq!(got.value()["sample"]["failure-max-age"], json!("2m"));
    assert_eq!(got.value()["locked"]["on"], json!(false));
    assert_eq!(
        got.source_of("sample.failure-max-age"),
        Some(&Source::Env("OVERBRIDGE_SAMPLE_FAILURE_MAX_AGE".into()))
    );
}

#[test]
fn the_schema_fragment_names_each_section_with_reload_and_scope() {
    let schema = registry().schema_fragment();

    assert_eq!(schema["properties"]["sample"]["x-reload"], "hot");
    assert_eq!(schema["properties"]["sample"]["x-scope"], "repo");
    assert_eq!(schema["properties"]["locked"]["x-reload"], "restart");
    assert_eq!(schema["properties"]["locked"]["x-scope"], "root");
    assert_eq!(
        schema["properties"]["sample"]["properties"]["keep"]["description"],
        "How much output to keep."
    );
}

#[test]
fn a_resolved_config_carries_the_linked_sections_through() {
    let root =
        parse_yaml("checkq:\n  history:\n    kept-runs: 7\n", "config.yml").unwrap_or_default();
    let layers = root_layers_from(
        Some(&root),
        "config.yml",
        ob_provider_all::PROVIDERS.vocabulary(),
    )
    .expect("root layers");
    let repo =
        parse_yaml("checkq:\n  cache:\n    kept-passes: 5\n", "overbridge.yml").unwrap_or_default();

    let with =
        resolve_config(Some(&repo), None, "overbridge.yml", &layers, None).expect("resolves");
    let without = resolve_config(None, None, "overbridge.yml", &layers, None).expect("resolves");

    assert_eq!(
        with.get("checkq"),
        Some(&json!({ "cache": { "kept-passes": 5 } }))
    );
    assert_eq!(without.get("checkq"), None);
}
