//! What would leave a new tab's agent without the overbridge skills, checked before the workspace exists (`pluginProblems`,
//! `requiredSkillProblems` and `agyPluginProblems` of `src/plugins.ts` and `src/agy.ts`, `bundledModProblems` of `src/mods.ts`).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;

use crate::agy::{PLUGIN_FOLDERS, REQUIRED_SKILLS};
use crate::plugins::{REINSTALL_HINT, marketplace_entries};

const MARKETPLACE_FILE: &str = ".claude-plugin/marketplace.json";

/// Problems that leave a new session without the overbridge skills, each with its fix.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginProblems {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// A marketplace Claude already knows, as `claude plugin marketplace list --json` prints it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownMarketplace {
    pub name: String,
    pub source: String,
    pub path: Option<String>,
    pub repo: Option<String>,
    pub url: Option<String>,
}

/// The marketplaces in `claude plugin marketplace list --json` output; none when it is not JSON.
#[must_use]
pub fn parse_known_marketplaces(stdout: &str) -> Vec<KnownMarketplace> {
    let Ok(Json::Array(rows)) = serde_json::from_str::<Json>(stdout) else {
        return Vec::new();
    };
    let text = |row: &Json, key: &str| row.get(key).and_then(Json::as_str).map(str::to_owned);

    rows.iter()
        .filter_map(|row| {
            Some(KnownMarketplace {
                name: text(row, "name")?,
                source: text(row, "source")?,
                path: text(row, "path"),
                repo: text(row, "repo"),
                url: text(row, "url"),
            })
        })
        .collect()
}

/// Why a package's marketplace file cannot be read.
struct Unreadable(String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

/// The marketplace name and the `(name, source)` of each plugin the package at `root` ships, or why it cannot be read.
fn read_marketplace(root: &Path) -> Result<(String, Vec<(String, String)>), Unreadable> {
    let file = root.join(MARKETPLACE_FILE);
    let shown = file.display();

    if !file.exists() {
        return Err(Unreadable(format!(
            "{shown} is missing, so this overbridge install has no Claude plugins"
        )));
    }
    let text = fs::read_to_string(&file)
        .map_err(|fault| Unreadable(format!("{shown} is not valid JSON: {fault}")))?;
    let parsed: Json = serde_json::from_str(&text)
        .map_err(|fault| Unreadable(format!("{shown} is not valid JSON: {fault}")))?;
    let (Some(name), Some(plugins)) = (
        parsed.get("name").and_then(Json::as_str),
        parsed.get("plugins").and_then(Json::as_array),
    ) else {
        return Err(Unreadable(format!(
            "{shown} has no marketplace name and plugin list"
        )));
    };
    let entries = plugins
        .iter()
        .filter_map(|plugin| {
            Some((
                plugin.get("name")?.as_str()?.to_owned(),
                plugin.get("source")?.as_str()?.to_owned(),
            ))
        })
        .collect();

    Ok((name.to_owned(), entries))
}

/// The bundled mod folders the package's marketplace lists but does not hold, leaving out `overridden` names, each with its fix.
#[must_use]
pub fn bundled_mod_problems(dir: &Path, overridden: &[&str]) -> Vec<String> {
    match marketplace_entries(dir, REINSTALL_HINT) {
        Err(fault) => vec![fault.to_string()],
        Ok(entries) => entries
            .iter()
            .filter(|(name, _)| !overridden.contains(&name.as_str()))
            .map(|(_, source)| dir.join(source))
            .filter(|folder| !folder.exists())
            .map(|folder| {
                format!(
                    "bundled mod folder {} is missing. Reinstall overbridge.",
                    folder.display()
                )
            })
            .collect(),
    }
}

/// Check the package at `root` can supply the plugins.
///
/// A missing bundle is an error. A marketplace of the same name registered from
/// elsewhere is a warning: its skills still load, but they may not match this overbridge. `bundled` are the warnings about bundled mods.
#[must_use]
pub fn plugin_problems(
    root: &Path,
    known: &[KnownMarketplace],
    bundled: Vec<String>,
) -> PluginProblems {
    let (name, plugins) = match read_marketplace(root) {
        Ok(found) => found,
        Err(why) => {
            return PluginProblems {
                errors: vec![format!(
                    "{why}. Reinstall overbridge from a build that ships .claude-plugin/, plugin/ and plugin-review/."
                )],
                warnings: Vec::new(),
            };
        }
    };
    let errors = plugins
        .iter()
        .map(|(_, source)| root.join(source))
        .filter(|folder| !folder.exists())
        .map(|folder| {
            format!(
                "plugin folder {} is missing. Reinstall overbridge.",
                folder.display()
            )
        })
        .collect();
    let here = root.to_string_lossy();
    let clash = known.iter().find(|market| {
        market.name == name
            && !(market.source == "directory" && market.path.as_deref() == Some(here.as_ref()))
    });
    let mut warnings = Vec::new();

    if let Some(market) = clash {
        let from = market
            .path
            .as_ref()
            .or(market.repo.as_ref())
            .or(market.url.as_ref())
            .unwrap_or(&market.source);

        warnings.push(format!(
            "Claude has a '{}' marketplace from {from}, not this install ({here}), so its skills may not match. Remove it with `claude plugin marketplace remove {}`.",
            market.name, market.name
        ));
    }
    warnings.extend(bundled);

    PluginProblems { errors, warnings }
}

/// Where Claude loads skills from: the user's skills folder and the `skills/` of each installed plugin. `config` is Claude's config folder.
#[must_use]
pub fn skill_dirs(config: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![config.join("skills")];
    let listed = fs::read_to_string(config.join("plugins").join("installed_plugins.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok());

    if let Some(Json::Object(plugins)) = listed.as_ref().and_then(|list| list.get("plugins")) {
        let installs = plugins
            .values()
            .flat_map(|entries| entries.as_array().into_iter().flatten())
            .filter_map(|entry| entry.get("installPath").and_then(Json::as_str))
            .filter(|path| !path.is_empty());

        dirs.extend(installs.map(|path| Path::new(path).join("skills")));
    }

    dirs
}

/// One error per required skill that no skills folder holds, each with its fix.
#[must_use]
pub fn required_skill_problems(dirs: &[PathBuf]) -> Vec<String> {
    REQUIRED_SKILLS
        .iter()
        .filter(|name| !dirs.iter().any(|dir| dir.join(name).join("SKILL.md").exists()))
        .map(|name| {
            let first = dirs.first().map_or_else(String::new, |dir| dir.display().to_string());

            format!(
                "the '{name}' skill is not installed, and the overbridge skills depend on it. Install it (a skill folder with {name}/SKILL.md under {first})."
            )
        })
        .collect()
}

/// Errors for plugin files Claude cannot load.
///
/// A package whose skill files are symlinks (Claude's plugin cache copy drops them, so every skill is then unknown), and installed plugin
/// skill folders that hold nothing. `dirs` is `skill_dirs`, whose first entry is the user's own.
#[must_use]
pub fn hollow_plugin_problems(package: &Path, dirs: &[PathBuf]) -> Vec<String> {
    let linked = PLUGIN_FOLDERS
        .iter()
        .map(|folder| package.join(folder).join("skills"))
        .flat_map(|skills| subfolders(&skills))
        .map(|skill| skill.join("SKILL.md"))
        .find(|file| fs::symlink_metadata(file).is_ok_and(|meta| meta.file_type().is_symlink()));
    let empty = dirs
        .iter()
        .skip(1)
        .flat_map(|skills| subfolders(skills))
        .find(|skill| fs::read_dir(skill).is_ok_and(|mut entries| entries.next().is_none()));
    let mut problems = Vec::new();

    if let Some(file) = linked {
        problems.push(format!(
            "{} is a symlink. Claude's plugin cache copies a package without its symlinks, so every overbridge skill is then unknown (/pickup, /loop-item). Ship real files in the package, not a symlink join.",
            file.display()
        ));
    }

    if let Some(skill) = empty {
        problems.push(format!(
            "the installed plugin folder {} is empty, so its skill is unknown. Remove the plugin's folder under the Claude plugin cache, then run `overbridge upgrade` (or `claude plugin marketplace update`).",
            skill.display()
        ));
    }

    problems
}

/// The folders directly under `dir`, none when it cannot be read.
fn subfolders(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect()
        },
    )
}

/// Problems that leave a new agy workspace without its agent, the overbridge skills or the skills they require, each with its fix.
///
/// `agent` is the name of agy's program, `on_path` whether it was found, `skills` what `required_skill_problems` said.
#[must_use]
pub fn agy_plugin_problems(
    package: &Path,
    agent: &str,
    on_path: bool,
    skills: Vec<String>,
) -> PluginProblems {
    let mut errors = Vec::new();

    if !on_path {
        errors.push(format!(
            "{agent} is not on PATH. Install the Antigravity CLI, or start the workspace with --agent claude."
        ));
    }

    for folder in PLUGIN_FOLDERS {
        let dir = package.join(folder).join("skills");

        if !dir.exists() {
            errors.push(format!(
                "skills folder {} is missing. Reinstall overbridge.",
                dir.display()
            ));
        }
    }
    errors.extend(skills);

    PluginProblems {
        errors,
        warnings: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{
        KnownMarketplace, PluginProblems, agy_plugin_problems, hollow_plugin_problems,
        parse_known_marketplaces, plugin_problems,
    };

    /// A package with a marketplace named `name` listing `listed`, and the folders of `present` on disk.
    fn package(dir: &Path, name: &str, listed: &[&str], present: &[&str]) {
        let plugins: Vec<String> = listed
            .iter()
            .map(|plugin| format!(r#"{{"name":"{plugin}","source":"{plugin}"}}"#))
            .collect();
        fs::create_dir_all(dir.join(".claude-plugin")).unwrap();
        fs::write(
            dir.join(".claude-plugin/marketplace.json"),
            format!(r#"{{"name":"{name}","plugins":[{}]}}"#, plugins.join(",")),
        )
        .unwrap();

        for folder in present {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
    }

    fn known(name: &str, source: &str, path: Option<&str>, repo: Option<&str>) -> KnownMarketplace {
        KnownMarketplace {
            name: name.to_owned(),
            source: source.to_owned(),
            path: path.map(str::to_owned),
            repo: repo.map(str::to_owned),
            url: None,
        }
    }

    #[test]
    fn a_package_without_a_marketplace_is_an_error() {
        let root = tempfile::tempdir().unwrap();

        assert_eq!(
            plugin_problems(root.path(), &[], vec!["bundled".to_owned()]),
            PluginProblems {
                errors: vec![format!(
                    "{}/.claude-plugin/marketplace.json is missing, so this overbridge install has no Claude plugins. Reinstall overbridge from a build that ships .claude-plugin/, plugin/ and plugin-review/.",
                    root.path().display()
                )],
                warnings: Vec::new(),
            }
        );
    }

    #[test]
    fn a_missing_plugin_folder_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        package(
            root.path(),
            "overbridge",
            &["plugin", "plugin-review"],
            &["plugin"],
        );

        assert_eq!(
            plugin_problems(root.path(), &[], Vec::new()),
            PluginProblems {
                errors: vec![format!(
                    "plugin folder {}/plugin-review is missing. Reinstall overbridge.",
                    root.path().display()
                )],
                warnings: Vec::new(),
            }
        );
    }

    #[rstest]
    #[case::other_directory(
        "overbridge",
        "directory",
        Some("/elsewhere"),
        None,
        Some("from /elsewhere")
    )]
    #[case::github_repo(
        "overbridge",
        "github",
        None,
        Some("owner/repo"),
        Some("from owner/repo")
    )]
    #[case::bare_source("overbridge", "settings", None, None, Some("from settings"))]
    #[case::same_directory("overbridge", "directory", Some("HERE"), None, None)]
    #[case::same_path_other_source("overbridge", "github", Some("HERE"), None, Some("from HERE"))]
    #[case::other_name("another", "directory", Some("/elsewhere"), None, None)]
    fn only_a_same_name_marketplace_from_elsewhere_warns(
        #[case] name: &str,
        #[case] source: &str,
        #[case] path: Option<&str>,
        #[case] repo: Option<&str>,
        #[case] origin: Option<&str>,
    ) {
        let root = tempfile::tempdir().unwrap();
        package(root.path(), "overbridge", &["plugin"], &["plugin"]);
        let here = root.path().display().to_string();
        let path = path.map(|text| text.replace("HERE", &here));
        let origin = origin.map(|text| text.replace("HERE", &here));

        let got = plugin_problems(
            root.path(),
            &[known(name, source, path.as_deref(), repo)],
            Vec::new(),
        );

        let want: Vec<String> = origin
            .map(|from| {
                format!(
                    "Claude has a 'overbridge' marketplace {from}, not this install ({here}), so its skills may not match. Remove it with `claude plugin marketplace remove overbridge`."
                )
            })
            .into_iter()
            .collect();
        assert_eq!(
            got,
            PluginProblems {
                errors: Vec::new(),
                warnings: want
            }
        );
    }

    #[test]
    fn bundled_warnings_follow_the_clash_warning() {
        let root = tempfile::tempdir().unwrap();
        package(root.path(), "overbridge", &["plugin"], &["plugin"]);
        let here = root.path().display();

        let got = plugin_problems(
            root.path(),
            &[known("overbridge", "github", None, Some("owner/repo"))],
            vec!["bundled one".to_owned(), "bundled two".to_owned()],
        );

        assert_eq!(
            got.warnings,
            [
                format!(
                    "Claude has a 'overbridge' marketplace from owner/repo, not this install ({here}), so its skills may not match. Remove it with `claude plugin marketplace remove overbridge`."
                ),
                "bundled one".to_owned(),
                "bundled two".to_owned(),
            ]
        );
        assert_eq!(got.errors, Vec::<String>::new());
    }

    #[test]
    fn bundled_warnings_pass_through_when_nothing_clashes() {
        let root = tempfile::tempdir().unwrap();
        package(root.path(), "overbridge", &["plugin"], &["plugin"]);

        assert_eq!(
            plugin_problems(root.path(), &[], vec!["bundled one".to_owned()]),
            PluginProblems {
                errors: Vec::new(),
                warnings: vec!["bundled one".to_owned()],
            }
        );
    }

    #[rstest]
    #[case::on_path_and_present(true, &["plugin", "plugin-review"], &[])]
    #[case::not_on_path(false, &["plugin", "plugin-review"], &["claude-agy is not on PATH. Install the Antigravity CLI, or start the workspace with --agent claude."])]
    #[case::one_skills_folder_missing(true, &["plugin"], &["skills folder PKG/plugin-review/skills is missing. Reinstall overbridge."])]
    #[case::both_missing_and_off_path(
        false,
        &[],
        &[
            "claude-agy is not on PATH. Install the Antigravity CLI, or start the workspace with --agent claude.",
            "skills folder PKG/plugin/skills is missing. Reinstall overbridge.",
            "skills folder PKG/plugin-review/skills is missing. Reinstall overbridge.",
        ]
    )]
    fn agy_needs_its_program_and_the_skills_folders(
        #[case] on_path: bool,
        #[case] present: &[&str],
        #[case] want: &[&str],
    ) {
        let package = tempfile::tempdir().unwrap();

        for folder in present {
            fs::create_dir_all(package.path().join(folder).join("skills")).unwrap();
        }
        let shown = package.path().display().to_string();
        let want: Vec<String> = want
            .iter()
            .map(|line| line.replace("PKG", &shown))
            .collect();

        assert_eq!(
            agy_plugin_problems(package.path(), "claude-agy", on_path, Vec::new()),
            PluginProblems {
                errors: want,
                warnings: Vec::new()
            }
        );
    }

    #[test]
    fn agy_keeps_the_required_skill_errors_last() {
        let package = tempfile::tempdir().unwrap();
        fs::create_dir_all(package.path().join("plugin/skills")).unwrap();
        fs::create_dir_all(package.path().join("plugin-review/skills")).unwrap();

        assert_eq!(
            agy_plugin_problems(package.path(), "agy", true, vec!["skill gone".to_owned()]).errors,
            ["skill gone"]
        );
    }

    type MarketplaceRow<'row> = (
        &'row str,
        &'row str,
        Option<&'row str>,
        Option<&'row str>,
        Option<&'row str>,
    );

    #[rstest]
    #[case::not_json("not json", &[])]
    #[case::empty("", &[])]
    #[case::an_object("{\"name\":\"a\",\"source\":\"directory\"}", &[])]
    #[case::missing_name("[{\"source\":\"directory\"}]", &[])]
    #[case::missing_source("[{\"name\":\"a\"}]", &[])]
    #[case::wrong_type("[{\"name\":\"a\",\"source\":3}]", &[])]
    #[case::complete_rows_survive(
        "[{\"name\":\"a\"},{\"name\":\"b\",\"source\":\"github\",\"repo\":\"o/r\",\"url\":\"u\"},{\"name\":\"c\",\"source\":\"directory\",\"path\":\"/p\"}]",
        &[("b", "github", None, Some("o/r"), Some("u")), ("c", "directory", Some("/p"), None, None)]
    )]
    fn known_marketplaces_skip_what_is_not_a_full_row(
        #[case] stdout: &str,
        #[case] want: &[MarketplaceRow<'_>],
    ) {
        let want: Vec<KnownMarketplace> = want
            .iter()
            .map(|(name, source, path, repo, url)| KnownMarketplace {
                name: (*name).to_owned(),
                source: (*source).to_owned(),
                path: path.map(str::to_owned),
                repo: repo.map(str::to_owned),
                url: url.map(str::to_owned),
            })
            .collect();

        assert_eq!(parse_known_marketplaces(stdout), want);
    }

    #[test]
    fn symlinked_skill_files_and_empty_installed_skills_are_errors() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real.md");
        let skill = root.path().join("pkg/plugin/skills/pickup");
        let cached = root.path().join("cache/skills/pickup");
        fs::write(&real, "x").unwrap();
        fs::create_dir_all(&skill).unwrap();
        fs::create_dir_all(&cached).unwrap();
        std::os::unix::fs::symlink(&real, skill.join("SKILL.md")).unwrap();
        let dirs = vec![root.path().join("none"), root.path().join("cache/skills")];

        let got = hollow_plugin_problems(&root.path().join("pkg"), &dirs);

        assert_eq!(got.len(), 2);
        assert!(got[0].starts_with(&format!(
            "{} is a symlink.",
            skill.join("SKILL.md").display()
        )));
        assert!(got[1].starts_with(&format!(
            "the installed plugin folder {} is empty,",
            cached.display()
        )));

        fs::remove_file(skill.join("SKILL.md")).unwrap();
        fs::write(skill.join("SKILL.md"), "x").unwrap();
        fs::write(cached.join("SKILL.md"), "x").unwrap();

        assert_eq!(
            hollow_plugin_problems(&root.path().join("pkg"), &dirs),
            Vec::<String>::new()
        );
    }
}
