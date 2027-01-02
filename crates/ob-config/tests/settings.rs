//! The settings report and the batch save behind the Settings screen.

use std::path::PathBuf;

use ob_config::{
    CommentMode, Registry, SettingChange, SettingSource, check_settings, comment_mode,
    load_root_layers, read_settings, save_settings,
};
use ob_section::{Reload, Scope, Section, SectionInfo};
use pretty_assertions::assert_eq;
use rstest::rstest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

type Fallible = Result<(), Box<dyn std::error::Error>>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
struct Sample {
    max_depth: u32,
    intensity: String,
}

impl Section for Sample {
    const NAME: &'static str = "stack";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Root;
}

fn registry() -> Registry {
    Registry::new(&[SectionInfo::of::<Sample>()])
}

struct Root(tempfile::TempDir);

impl Root {
    fn new(config: &str, app: Option<&str>) -> Result<Self, std::io::Error> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("config.yml"), config)?;

        if let Some(app) = app {
            std::fs::write(dir.path().join("app-settings.json"), app)?;
        }

        Ok(Self(dir))
    }

    fn config(&self) -> PathBuf {
        self.0.path().join("config.yml")
    }

    fn app(&self) -> Option<String> {
        std::fs::read_to_string(self.0.path().join("app-settings.json")).ok()
    }
}

fn changes(list: Value) -> Result<Vec<SettingChange>, serde_json::Error> {
    serde_json::from_value(list)
}

#[test]
fn every_role_has_a_cell_and_only_the_orchestrator_has_none_per_repo() -> Fallible {
    let root = Root::new("agent-roles:\n  reviewer:\n    model: opus\n", None)?;

    let report = read_settings(
        &root.config(),
        &Registry::default(),
        &|_| None,
        ob_provider_all::PROVIDERS.vocabulary(),
    )?;
    let cells: Vec<_> = report
        .settings
        .iter()
        .filter(|entry| entry.key.rsplit('.').next() == Some("model"))
        .map(|entry| (entry.key.as_str(), entry.value.to_string(), entry.per_repo))
        .collect();

    assert_eq!(
        cells,
        [
            ("agent-roles.reviewer.model", r#""opus""#.to_owned(), true),
            ("agent-roles.orchestrator.model", "null".to_owned(), false),
            ("agent-roles.implementer.model", "null".to_owned(), true),
            ("agent-roles.check-wake.model", "null".to_owned(), true),
            ("agent-roles.planning.model", "null".to_owned(), true),
        ]
    );

    Ok(())
}

#[rstest]
#[case::no_repo(None, "g", "high")]
#[case::other_repo(Some("api"), "g", "high")]
#[case::field_by_field(Some("web"), "app", "low")]
#[case::config_over_app(Some("cli"), "cfg", "high")]
fn a_repo_lays_its_roles_over_the_global_ones(
    #[case] repo: Option<&str>,
    #[case] model: &str,
    #[case] effort: &str,
) -> Fallible {
    let root = Root::new(
        "agent-roles:\n  implementer:\n    model: g\n    effort: high\nrepos:\n  web:\n    agent-roles:\n      implementer:\n        effort: low\n  cli:\n    agent-roles:\n      implementer:\n        model: cfg\n",
        Some(
            r#"{"repos":{"web":{"agent-roles":{"implementer":{"model":"app"}}},"cli":{"agent-roles":{"implementer":{"model":"app"}}}}}"#,
        ),
    )?;

    let roles = load_root_layers(&root.config(), ob_provider_all::PROVIDERS.vocabulary())?
        .json_for_repo(repo);

    assert_eq!(
        roles.pointer("/agentRoles/implementer"),
        Some(&json!({"model": model, "effort": effort}))
    );

    Ok(())
}

#[test]
fn the_report_names_each_value_and_where_it_comes_from() -> Fallible {
    let root = Root::new(
        "stack:\n  max-depth: 4\nrepos:\n  web:\n    commands:\n      test: a\n",
        Some(
            r#"{"defaults":{"commands":{"lint":"b"}},"repos":{"web":{"commands":{"format":"c"}}}}"#,
        ),
    )?;

    let report = read_settings(
        &root.config(),
        &registry(),
        &|_| None,
        ob_provider_all::PROVIDERS.vocabulary(),
    )?;
    let set: Vec<_> = report
        .settings
        .iter()
        .filter(|entry| {
            ![
                "defaults.check-queue.",
                "defaults.hooks.enabled.",
                "defaults.comments.",
            ]
            .iter()
            .any(|listed| entry.key.starts_with(listed))
        })
        .filter(|entry| entry.source != SettingSource::Default || entry.key.starts_with("stack."))
        .collect();
    let shown = serde_json::to_value((&set, &report.repos))?;

    assert_eq!(
        shown,
        json!([
            [
                {"key": "stack.max-depth", "value": 4, "source": "config", "line": 2, "perRepo": false, "restart": true},
                {"key": "stack.intensity", "value": "", "source": "default", "perRepo": false, "restart": true},
                {"key": "defaults.commands.lint", "value": "b", "source": "app", "perRepo": true, "restart": false},
            ],
            [{"name": "web", "settings": [
                {"key": "commands.format", "value": "c", "source": "app", "perRepo": true, "restart": false},
                {"key": "commands.test", "value": "a", "source": "config", "line": 6, "perRepo": true, "restart": false},
            ]}],
        ])
    );

    Ok(())
}

#[rstest]
#[case::unset("", "defaults.check-queue.heavy-max-parallel", "1", "default")]
#[case::no_default("", "defaults.check-queue.max-parallel", "null", "default")]
#[case::set_under_defaults(
    "defaults:\n  check-queue:\n    stall-seconds: 90\n",
    "defaults.check-queue.stall-seconds",
    "90",
    "config"
)]
fn each_check_queue_key_is_listed_once(
    #[case] config: &str,
    #[case] key: &str,
    #[case] value: &str,
    #[case] source: &str,
) -> Fallible {
    let root = Root::new(config, None)?;

    let report = read_settings(
        &root.config(),
        &Registry::default(),
        &|_| None,
        ob_provider_all::PROVIDERS.vocabulary(),
    )?;
    let shown: Vec<_> = report
        .settings
        .iter()
        .filter(|entry| entry.key == key)
        .map(|entry| (entry.value.to_string(), serde_json::json!(entry.source)))
        .collect();

    assert_eq!(shown, [(value.to_owned(), json!(source))]);

    Ok(())
}

#[rstest]
#[case::unset("", "defaults.shell", json!([null, "default"]))]
#[case::unset_list("", "guard.deny", json!([[], "default"]))]
#[case::set("guard:\n  browser-mcp: true\n", "guard.browser-mcp", json!([true, "config"]))]
#[case::mapping_stays_whole(
    "defaults:\n  ide:\n    name: zed\n",
    "defaults.ide",
    json!([{"name": "zed"}, "config"])
)]
fn a_key_with_a_row_is_listed_once_set_or_not(
    #[case] config: &str,
    #[case] key: &str,
    #[case] expected: Value,
) -> Fallible {
    let root = Root::new(config, None)?;

    let report = read_settings(
        &root.config(),
        &Registry::default(),
        &|_| None,
        ob_provider_all::PROVIDERS.vocabulary(),
    )?;
    let shown: Vec<_> = report
        .settings
        .iter()
        .filter(|entry| entry.key == key)
        .map(|entry| json!([entry.value, entry.source]))
        .collect();

    assert_eq!(shown, [expected]);

    Ok(())
}

#[rstest]
#[case::editor(json!({"key": "defaults.ide", "value": "zed"}))]
#[case::idle_days(json!({"key": "defaults.icebox.idle-days", "value": 7}))]
#[case::denies(json!({"key": "guard.deny", "value": [{"pattern": "rm -rf", "reason": "no"}]}))]
fn a_row_key_outside_the_sections_saves(#[case] change: Value) -> Fallible {
    let root = Root::new("", None)?;

    let batch = changes(json!([change]))?;
    let batch: Vec<_> = batch.iter().map(SettingChange::borrowed).collect();

    check_settings(
        &root.config(),
        (
            &Registry::default(),
            ob_provider_all::PROVIDERS.vocabulary(),
        ),
        &batch,
    )?;

    Ok(())
}

#[rstest]
#[case::on("", "true", "default")]
#[case::off_in_the_app(
    r#"{"defaults":{"hooks":{"enabled":{"post-add":false}}}}"#,
    "false",
    "app"
)]
fn a_hook_switch_is_listed_once(
    #[case] app: &str,
    #[case] value: &str,
    #[case] source: &str,
) -> Fallible {
    let root = Root::new("", (!app.is_empty()).then_some(app))?;

    let report = read_settings(
        &root.config(),
        &Registry::default(),
        &|_| None,
        ob_provider_all::PROVIDERS.vocabulary(),
    )?;
    let shown: Vec<_> = report
        .settings
        .iter()
        .filter(|entry| entry.key == "defaults.hooks.enabled.post-add")
        .map(|entry| (entry.value.to_string(), json!(entry.source)))
        .collect();

    assert_eq!(shown, [(value.to_owned(), json!(source))]);

    Ok(())
}

#[test]
fn an_owner_hook_is_listed() -> Fallible {
    let root = Root::new(
        "owners:\n  acme:\n    hooks:\n      post-add: direnv allow\n",
        None,
    )?;

    let report = read_settings(
        &root.config(),
        &Registry::default(),
        &|_| None,
        ob_provider_all::PROVIDERS.vocabulary(),
    )?;
    let shown: Vec<_> = report
        .settings
        .iter()
        .filter(|entry| entry.key.starts_with("owners."))
        .map(|entry| (entry.key.as_str(), entry.value.clone(), entry.line))
        .collect();

    assert_eq!(
        shown,
        [("owners.acme.hooks.post-add", json!("direnv allow"), Some(4))]
    );

    Ok(())
}

#[rstest]
#[case::a_command(json!({"key": "defaults.hooks.post-add", "value": "rm -rf ."}))]
#[case::a_repo_command(json!({"key": "repos.web.hooks.post-pr", "value": "x"}))]
#[case::a_whole_table(json!({"key": "defaults.hooks", "value": {"pre-remove": "x"}}))]
#[case::inside_defaults(json!({"key": "defaults", "value": {"hooks": {"post-add": "x"}}}))]
#[case::for_a_named_repo(json!({"key": "hooks.post-add", "repo": "web", "value": "x"}))]
fn the_app_cannot_write_a_hook_command(#[case] change: Value) -> Fallible {
    let root = Root::new("", None)?;
    let batch = changes(json!([change]))?;
    let batch: Vec<_> = batch.iter().map(SettingChange::borrowed).collect();

    let saved = save_settings(
        &root.config(),
        (
            &Registry::default(),
            ob_provider_all::PROVIDERS.vocabulary(),
        ),
        &batch,
    );

    assert!(saved.is_err(), "{saved:?}");
    assert_eq!(root.app(), None);

    Ok(())
}

#[rstest]
#[case::locked(
    "max-workspaces: 3\n",
    json!({"key": "max-workspaces", "value": 4}),
    "max-workspaces: locked, config.yml:1 sets it"
)]
#[case::locked_under_defaults(
    "defaults:\n  commands:\n    test: mine\n",
    json!({"key": "defaults.commands.test", "value": "x"}),
    "defaults.commands.test: locked, config.yml:3 sets it"
)]
#[case::locked_in_the_other_spelling(
    "defaults:\n  stack:\n    max-depth: 2\n",
    json!({"key": "stack.max-depth", "value": 4}),
    "stack.max-depth: locked, config.yml:3 sets it"
)]
#[case::bad_value("", json!({"key": "stack.max-depth", "value": "many"}), "stack")]
#[case::unknown_key("", json!({"key": "nope", "value": 1}), "unknown key 'nope'")]
fn one_refused_change_saves_nothing(
    #[case] config: &str,
    #[case] refused: Value,
    #[case] why: &str,
) -> Fallible {
    let root = Root::new(config, None)?;
    let batch = changes(json!([{"key": "defaults.commands.lint", "value": "fine"}, refused]))?;
    let batch: Vec<_> = batch.iter().map(SettingChange::borrowed).collect();

    for result in [
        check_settings(
            &root.config(),
            (&registry(), ob_provider_all::PROVIDERS.vocabulary()),
            &batch,
        ),
        save_settings(
            &root.config(),
            (&registry(), ob_provider_all::PROVIDERS.vocabulary()),
            &batch,
        ),
    ] {
        let said = result.err().map_or_default(|err| err.to_string());
        assert!(said.contains(why), "{said}");
    }
    assert_eq!(root.app(), None);

    Ok(())
}

#[test]
fn a_batch_writes_and_resets_together_and_a_check_writes_nothing() -> Fallible {
    let root = Root::new("", Some(r#"{"defaults":{"commands":{"lint":"old"}}}"#))?;
    let batch = changes(
        json!([{"key": "defaults.commands.lint"}, {"key": "stack.max-depth", "value": 2}]),
    )?;
    let batch: Vec<_> = batch.iter().map(SettingChange::borrowed).collect();

    check_settings(
        &root.config(),
        (&registry(), ob_provider_all::PROVIDERS.vocabulary()),
        &batch,
    )?;
    assert_eq!(
        root.app().as_deref(),
        Some(r#"{"defaults":{"commands":{"lint":"old"}}}"#)
    );

    save_settings(
        &root.config(),
        (&registry(), ob_provider_all::PROVIDERS.vocabulary()),
        &batch,
    )?;
    let saved: Value = serde_json::from_str(&root.app().unwrap_or_default())?;
    assert_eq!(saved, json!({"stack": {"max-depth": 2}}));

    Ok(())
}

#[test]
fn a_map_with_dotted_names_is_one_entry_and_startup_keys_say_restart() -> Fallible {
    let root = Root::new(
        "",
        Some(
            r#"{"warm":{"my.app":["make"]},"perf":{"live-export":false},"watch":{"webhooks":{"port":9000}}}"#,
        ),
    )?;

    let report = read_settings(
        &root.config(),
        &Registry::default(),
        &|_| None,
        ob_provider_all::PROVIDERS.vocabulary(),
    )?;
    let shown: Vec<_> = report
        .settings
        .iter()
        .filter(|entry| entry.source != SettingSource::Default)
        .map(|entry| (entry.key.as_str(), entry.value.to_string(), entry.restart))
        .collect();

    assert_eq!(
        shown,
        [
            ("warm", r#"{"my.app":["make"]}"#.to_owned(), false),
            ("perf.live-export", "false".to_owned(), true),
            ("watch.webhooks.port", "9000".to_owned(), true),
        ]
    );

    Ok(())
}

#[test]
fn a_saved_comment_mode_changes_what_agents_may_post() -> Fallible {
    let root = Root::new("", None)?;
    let dir = root.0.path();
    let save = |change: Value| -> Fallible {
        let batch = changes(json!([change]))?;
        let batch: Vec<_> = batch.iter().map(SettingChange::borrowed).collect();

        Ok(save_settings(
            &root.config(),
            (
                &Registry::default(),
                ob_provider_all::PROVIDERS.vocabulary(),
            ),
            &batch,
        )?)
    };
    let modes = || {
        (
            comment_mode(dir, None, ["app"], ob_provider_all::PROVIDERS.vocabulary()),
            comment_mode(dir, None, ["lib"], ob_provider_all::PROVIDERS.vocabulary()),
        )
    };

    save(json!({"key": "defaults.comments.mode", "value": "none"}))?;
    assert_eq!(modes(), (CommentMode::None, CommentMode::None));

    save(json!({"key": "comments.mode", "repo": "app", "value": "all"}))?;
    assert_eq!(modes(), (CommentMode::All, CommentMode::None));

    save(json!({"key": "comments.mode", "repo": "app"}))?;
    assert_eq!(modes(), (CommentMode::None, CommentMode::None));

    Ok(())
}
