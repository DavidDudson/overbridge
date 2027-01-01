use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{load_config_file, load_root_layers};

type Fallible = Result<(), Box<dyn std::error::Error>>;

struct Root {
    dir: tempfile::TempDir,
}

impl Root {
    fn new(config: &str, app: Option<&str>) -> Result<Self, std::io::Error> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("config.yml"), config)?;

        if let Some(app) = app {
            std::fs::write(dir.path().join(APP_SETTINGS_FILE), app)?;
        }

        Ok(Self { dir })
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("config.yml")
    }

    fn app(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(APP_SETTINGS_FILE)).ok()
    }

    fn repo_file(&self, text: &str) -> Result<PathBuf, std::io::Error> {
        let path = self.dir.path().join("overbridge.yml");
        std::fs::write(&path, text)?;

        Ok(path)
    }

    /// `commands.test` of repo `web`, whose own file is `repo`.
    fn test_command(&self, repo: &str) -> Result<Option<Value>, Box<dyn std::error::Error>> {
        let layers = load_root_layers(&self.config(), ob_provider_all::PROVIDERS.vocabulary())?;
        let config = load_config_file(&self.repo_file(repo)?, Some("web"), &layers, None)?;

        Ok(get_config_value(&config, "commands.test"))
    }
}

const NONE: &str = "{}";
const APP_GLOBAL: &str = "defaults:\n  commands:\n    test: app-global\n";
const APP_REPO: &str = "repos:\n  web:\n    commands:\n      test: app-repo\n";
const OWN: &str = "commands:\n  test: repo-file\n";

#[rstest]
#[case::app_fills_a_gap(NONE, APP_GLOBAL, NONE, "app-global")]
#[case::config_defaults_win(
    "defaults:\n  commands:\n    test: config\n",
    APP_GLOBAL,
    NONE,
    "config"
)]
#[case::repo_file_beats_app_global(NONE, APP_GLOBAL, OWN, "repo-file")]
#[case::app_repo_beats_repo_file(NONE, APP_REPO, OWN, "app-repo")]
#[case::config_repos_beat_app_repo(
    "repos:\n  web:\n    commands:\n      test: config\n",
    APP_REPO,
    OWN,
    "config"
)]
fn layers_in_order(
    #[case] config: &str,
    #[case] app: &str,
    #[case] repo: &str,
    #[case] want: &str,
) -> Fallible {
    let root = Root::new(config, Some(app))?;

    assert_eq!(root.test_command(repo)?, Some(json!(want)));

    Ok(())
}

#[test]
fn a_root_block_in_config_yml_wins_key_by_key() -> Fallible {
    let root = Root::new(
        "guard:\n  require-check: [vitest]\n",
        Some("guard:\n  require-check: [jest]\n  browser-mcp: true\n"),
    )?;
    let guard = load_root_layers(&root.config(), ob_provider_all::PROVIDERS.vocabulary())?
        .to_json()["guard"]
        .clone();

    assert_eq!(
        (&guard["requireCheck"], &guard["browserMcp"]),
        (&json!(["vitest"]), &json!(true))
    );

    Ok(())
}

#[rstest]
#[case::missing(None)]
#[case::empty(Some(""))]
fn without_app_settings_the_config_is_unchanged(#[case] app: Option<&str>) -> Fallible {
    let text = "# mine\ndefaults:\n  commands:\n    test: config\n";
    let root = Root::new(text, app)?;
    let alone = root_layers_from(
        Some(&parse_yaml(text, "config.yml")?),
        &root.config().display().to_string(),
        ob_provider_all::PROVIDERS.vocabulary(),
    )?;

    assert_eq!(
        load_root_layers(&root.config(), ob_provider_all::PROVIDERS.vocabulary())?,
        alone
    );
    assert_eq!(read_root_text(&root.config())?, text);

    Ok(())
}

#[test]
fn owners_are_refused() -> Fallible {
    let root = Root::new("", Some("owners: {}\n"))?;

    let refused = load_root_layers(&root.config(), ob_provider_all::PROVIDERS.vocabulary())
        .map_err(|err| err.to_string());

    assert!(refused.is_err_and(|why| why.ends_with("owners: only config.yml sets this")),);

    Ok(())
}

#[rstest]
#[case::set_in_config("defaults.commands.test", None, Origin::ConfigYml { line: 4 })]
#[case::under_defaults("defaults.commands.lint", None, Origin::App)]
#[case::app_global("commands.lint", None, Origin::App)]
#[case::config_global("commands.test", None, Origin::ConfigYml { line: 4 })]
#[case::config_repo("commands.format", Some("web"), Origin::ConfigYml { line: 8 })]
#[case::repo_file("commands.typecheck", Some("web"), Origin::RepoFile)]
#[case::unset("commands.build", Some("web"), Origin::Default)]
fn origin_names_the_winning_layer(
    #[case] key: &str,
    #[case] repo: Option<&str>,
    #[case] want: Origin,
) -> Fallible {
    let root = Root::new(
        "# mine\ndefaults:\n  commands:\n    test: config\nrepos:\n  web:\n    commands:\n      format: fmt\n",
        Some("defaults:\n  commands:\n    lint: app\n"),
    )?;
    let own = root.repo_file("commands:\n  typecheck: tsc\n")?;
    let setting = Setting {
        key,
        repo,
        owner: None,
    };

    assert_eq!(setting_origin(&root.config(), Some(&own), setting)?, want);

    Ok(())
}

fn save(root: &Root, key: &str, repo: Option<&str>, value: Option<&Value>) -> Result<(), String> {
    let change = Change { key, repo, value };

    save_setting(
        &root.config(),
        (
            &Registry::default(),
            ob_provider_all::PROVIDERS.vocabulary(),
        ),
        change,
    )
    .map_err(|err| err.to_string())
}

#[test]
fn set_then_reset_rewrites_only_the_app_file() -> Fallible {
    let config = "version: 1\n";
    let root = Root::new(config, None)?;

    save(
        &root,
        "commands.test",
        Some("web"),
        Some(&json!("just test")),
    )?;

    assert_eq!(root.test_command(NONE)?, Some(json!("just test")));

    save(&root, "commands.test", Some("web"), None)?;

    assert_eq!(root.app().as_deref().map(str::trim), Some("{}"));
    assert_eq!(std::fs::read_to_string(root.config())?, config);

    Ok(())
}

#[rstest]
#[case::locked("guard.browser-mcp", json!(true), "guard.browser-mcp: locked, config.yml:2 sets it")]
#[case::unknown("guard.nope", json!(true), "guard.nope: unknown key")]
#[case::bad_value("guard.require-check", json!(5), "guard.require-check")]
#[case::owners("owners.acme.ide", json!("zed"), "owners: only config.yml sets this")]
#[case::editor("editor", json!("vim"), "editor: only config.yml sets this")]
fn a_refused_save_writes_nothing(
    #[case] key: &str,
    #[case] value: Value,
    #[case] says: &str,
) -> Fallible {
    let root = Root::new("guard:\n  browser-mcp: false\n", None)?;

    let refused = save(&root, key, None, Some(&value));

    assert!(
        refused.clone().is_err_and(|why| why.contains(says)),
        "{refused:?}"
    );
    assert_eq!(root.app(), None);

    Ok(())
}

#[test]
fn the_app_repo_layer_never_covers_config_repos() {
    let config = json!({"repos": {"web": {"stack": {"max-depth": 3}}}});
    let app = json!({"repos": {"web": {"stack": {"max-depth": 2, "style": "branch"}}}});

    let layers = with_app(
        layers_for(Some(&config), None, Some("web"), None),
        Some(&app),
        Some("web"),
    );

    assert_eq!(
        layers.last().map(|layer| layer.value.clone()),
        Some(json!({"stack": {"style": "branch"}}))
    );
}

#[test]
fn a_broken_app_file_leaves_config_yml_as_written() -> Fallible {
    let text = "defaults:\n  commands:\n    test: config\n";
    let root = Root::new(text, Some("["))?;

    assert_eq!(read_root_text(&root.config())?, text);
    let refused = load_root_layers(&root.config(), ob_provider_all::PROVIDERS.vocabulary())
        .map_err(|err| err.to_string());

    assert!(refused.is_err_and(|why| why.contains(APP_SETTINGS_FILE)));

    Ok(())
}
