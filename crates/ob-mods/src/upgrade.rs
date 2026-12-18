//! `upgrade`: install a release with pnpm, point Claude's plugin marketplace at it and check the result.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::deps::Deps;
use crate::fail::{Fail, Res};
use crate::runner::Run;
use crate::shadow::remove_shadowing;

/// The npm package overbridge is published as.
const PACKAGE_NAME: &str = "@daviddudson/overbridge";

/// What the command prints for a wrong call.
pub(crate) const USAGE: &str = "usage: overbridge upgrade [<version>]";

/// pnpm's words for a registry it could not reach, which on a private registry usually means the VPN is off.
const UNREACHABLE: [&str; 6] = [
    "ERR_SOCKET_TIMEOUT",
    "FetchError",
    "ETIMEDOUT",
    "ECONNREFUSED",
    "ENOTFOUND",
    "EAI_AGAIN",
];

/// What `upgrade` runs and where.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Setup<'setup> {
    /// The working folder for the new CLI's checks.
    pub(crate) root: &'setup Path,
    pub(crate) root_config: &'setup Path,
    /// The program (and leading words) that runs the overbridge CLI for the closing checks.
    pub(crate) cli: &'setup [String],
    /// Why this process may not change the user's mods, or none.
    pub(crate) mods_refusal: Option<&'setup str>,
    /// The package folder this process runs from, to warn when PATH runs another install.
    pub(crate) running: Option<&'setup Path>,
    /// The time stamp that names a mod folder moved aside.
    pub(crate) stamp: &'setup str,
    /// The root config's `bundled-mods`.
    pub(crate) bundled_enabled: bool,
}

struct Install {
    link: PathBuf,
    version: String,
    real: PathBuf,
}

/// A marketplace Claude knows.
struct Known {
    name: String,
    source: String,
    path: Option<String>,
    repo: Option<String>,
    url: Option<String>,
}

fn last_line(text: &str) -> &str {
    text.trim().lines().last().unwrap_or_default().trim()
}

/// The error text for a failed command; a registry pnpm could not reach says to connect the VPN rather than retry.
fn command_failure(cmd: &[&str], run: &Run) -> String {
    let text = run.combined();
    let first = UNREACHABLE
        .iter()
        .filter_map(|word| text.find(word).map(|at| (at, *word)))
        .min_by_key(|(at, _)| *at)
        .map(|(_, word)| word);

    match (cmd.first(), first) {
        (Some(&"pnpm"), Some(word)) => format!(
            "`{}` could not reach a package registry ({word}). A registry on a private network needs its VPN: connect it, then run 'overbridge upgrade' again.",
            cmd.join(" ")
        ),
        _ => format!("`{}` failed:\n{text}", cmd.join(" ")),
    }
}

/// Run `cmd` and return its stdout, or the failure.
fn stdout_of(deps: &Deps<'_>, cmd: &[&str]) -> Res<String> {
    let run = deps.run(cmd, None);

    if run.ok {
        Ok(run.stdout)
    } else {
        Err(Fail(command_failure(cmd, &run)))
    }
}

fn installed_version(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join("package.json")).ok()?;
    let parsed: Value = serde_json::from_str(&text).ok()?;

    parsed.get("version")?.as_str().map(str::to_owned)
}

/// pnpm 10 links the package at `<root>/<name>`; pnpm 11+ gives each global package its own `<root>/<install>/node_modules/<name>`.
fn install_candidates(global_root: &Path) -> Vec<PathBuf> {
    let mut isolated: Vec<PathBuf> = fs::read_dir(global_root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('@') && !name.starts_with('.'))
        .map(|name| {
            global_root
                .join(name)
                .join("node_modules")
                .join(PACKAGE_NAME)
        })
        .collect();

    isolated.sort();

    let mut all = vec![global_root.join(PACKAGE_NAME)];

    all.extend(isolated);

    all
}

/// Semantic-version order: the numbers first, then a release before its pre-releases, then the pre-release words.
fn semver_order(left: &str, right: &str) -> Ordering {
    let split = |text: &str| -> (Vec<u64>, Option<String>) {
        let (core, pre) = text
            .split_once('-')
            .map_or((text, None), |(core, pre)| (core, Some(pre.to_owned())));

        (
            core.split('.')
                .map(|part| part.parse().unwrap_or(0))
                .collect(),
            pre,
        )
    };
    let ((left_core, left_pre), (right_core, right_pre)) = (split(left), split(right));

    left_core
        .cmp(&right_core)
        .then_with(|| match (left_pre, right_pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(one), Some(other)) => one.cmp(&other),
        })
}

fn find_installs(global_root: &Path) -> Vec<Install> {
    let mut found: Vec<Install> = install_candidates(global_root)
        .into_iter()
        .filter_map(|link| {
            let version = installed_version(&link)?;
            let real = fs::canonicalize(&link).ok()?;

            Some(Install {
                link,
                version,
                real,
            })
        })
        .collect();

    found.sort_by(|left, right| semver_order(&right.version, &left.version));

    found
}

fn known_marketplaces(stdout: &str) -> Vec<Known> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(stdout) else {
        return Vec::new();
    };
    let text = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);

    items
        .iter()
        .filter_map(|item| {
            Some(Known {
                name: text(item, "name")?,
                source: text(item, "source")?,
                path: text(item, "path"),
                repo: text(item, "repo"),
                url: text(item, "url"),
            })
        })
        .collect()
}

/// The marketplace the package at `pkg` ships: its name and plugins, or why it cannot be read.
fn read_marketplace(pkg: &Path) -> Res<(String, Vec<(String, String)>)> {
    let file = pkg.join(".claude-plugin/marketplace.json");
    let fail = |why: String| Fail(format!("{why}. Reinstall overbridge."));

    if !file.exists() {
        return Err(fail(format!(
            "{} is missing, so this overbridge install has no Claude plugins",
            file.display()
        )));
    }
    let text =
        fs::read_to_string(&file).map_err(|err| fail(format!("{}: {err}", file.display())))?;
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|err| fail(format!("{} is not valid JSON: {err}", file.display())))?;
    let none = || {
        fail(format!(
            "{} has no marketplace name and plugin list",
            file.display()
        ))
    };
    let name = parsed
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(none)?;
    let plugins = parsed
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(none)?;

    Ok((
        name.to_owned(),
        plugins
            .iter()
            .filter_map(|plugin| {
                Some((
                    plugin.get("name")?.as_str()?.to_owned(),
                    plugin.get("source")?.as_str()?.to_owned(),
                ))
            })
            .collect(),
    ))
}

/// Add `pkg` as a marketplace; when that fails after `previous` was removed, add `previous` back so Claude keeps working plugins.
fn add_marketplace(deps: &Deps<'_>, pkg: &Path, previous: Option<&Known>) -> Res<()> {
    let target = pkg.to_string_lossy();
    let cmd = ["claude", "plugin", "marketplace", "add", target.as_ref()];
    let added = deps.run(&cmd, None);

    if added.ok {
        return Ok(());
    }
    let source = previous.and_then(|known| {
        known
            .path
            .as_deref()
            .or(known.repo.as_deref())
            .or(known.url.as_deref())
    });
    let restored = source.is_some_and(|text| {
        deps.run(&["claude", "plugin", "marketplace", "add", text], None)
            .ok
    });
    let after = match (source, restored) {
        (None, _) => String::new(),
        (Some(text), true) => format!(" The previous marketplace ({text}) was added back."),
        (Some(text), false) => {
            format!(" Add the previous one back with 'claude plugin marketplace add {text}'.")
        }
    };

    Err(Fail(format!("{}{after}", command_failure(&cmd, &added))))
}

/// Point the plugin marketplace at the install in `pkg`, then install and update every plugin in it.
fn repoint_plugins(deps: &Deps<'_>, pkg: &Path) -> Res<()> {
    let (name, plugins) = read_marketplace(pkg)?;
    let known = known_marketplaces(&stdout_of(
        deps,
        &["claude", "plugin", "marketplace", "list", "--json"],
    )?);
    let current = known.iter().find(|entry| entry.name == name);
    let at_pkg = current.is_some_and(|entry| {
        entry.source == "directory" && entry.path.as_deref() == Some(&pkg.to_string_lossy())
    });

    if current.is_some() && !at_pkg {
        stdout_of(deps, &["claude", "plugin", "marketplace", "remove", &name])?;
    }
    if !at_pkg {
        add_marketplace(deps, pkg, current)?;
    }
    deps.say(&if at_pkg {
        format!("marketplace {name} already points at {}", pkg.display())
    } else {
        format!("marketplace {name} now points at {}", pkg.display())
    });

    plugins
        .iter()
        .try_for_each(|(plugin, _)| install_plugin(deps, &format!("{plugin}@{name}")))
}

fn install_plugin(deps: &Deps<'_>, id: &str) -> Res<()> {
    let install = deps.run(
        &["claude", "plugin", "install", "--scope", "user", id],
        None,
    );
    let update = deps.run(&["claude", "plugin", "update", "--scope", "user", id], None);

    if !install.ok && !update.ok {
        return Err(Fail(format!(
            "could not install or update the {id} plugin:\n{}\n{}",
            install.combined(),
            update.combined()
        )));
    }
    let said = last_line(if update.ok {
        &update.stdout
    } else {
        &install.stdout
    });

    deps.say(&format!(
        "plugin {id}: {}",
        if said.is_empty() { "up to date" } else { said }
    ));

    Ok(())
}

fn is_version(text: &str) -> bool {
    let (core, pre) = text
        .split_once('-')
        .map_or((text, None), |(core, pre)| (core, Some(pre)));
    let numbers: Vec<&str> = core.split('.').collect();

    numbers.len() == 3
        && numbers
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
        && pre.is_none_or(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.'))
        })
}

/// The version to install: the one asked for, else the registry's latest.
fn target_version(deps: &Deps<'_>, requested: Option<&str>) -> Res<String> {
    if let Some(asked) = requested {
        let bare = asked.strip_prefix('v').unwrap_or(asked);

        return if is_version(bare) {
            Ok(bare.to_owned())
        } else {
            Err(Fail(format!(
                "'{asked}' is not a version such as 1.2.3. {USAGE}"
            )))
        };
    }
    let out = stdout_of(deps, &["pnpm", "view", PACKAGE_NAME, "version"])?;
    let latest = last_line(&out);

    if is_version(latest) {
        Ok(latest.to_owned())
    } else {
        Err(Fail(format!(
            "pnpm view {PACKAGE_NAME} version printed '{latest}', not a version"
        )))
    }
}

/// Take the user mods that shadow a bundled mod out of the way, or say why not.
fn clear_shadowing(deps: &Deps<'_>, setup: &Setup<'_>, pkg: &Path) -> Res<()> {
    if !setup.bundled_enabled {
        return Ok(());
    }
    if let Some(refusal) = setup.mods_refusal {
        deps.say(&format!(
            "mods left alone: {refusal}. Run 'overbridge upgrade' there to clear user mods that shadow a bundled one."
        ));

        return Ok(());
    }
    for kept in remove_shadowing(deps, &pkg.join("mods"), setup.stamp)? {
        deps.say(&format!(
            "warning: mod {} overrides the bundled {} ({}); remove it with 'overbridge mods rm {}' to use the bundled one",
            kept.folder, kept.plugin, kept.detail, kept.folder
        ));
    }

    Ok(())
}

/// Install the target release unless it is the only one installed already.
fn install_release(deps: &Deps<'_>, target: &str, previous: &[Install]) -> Res<()> {
    let before = previous.first().map(|found| found.version.as_str());

    if previous.len() == 1 && before == Some(target) {
        deps.say(&format!("{PACKAGE_NAME}@{target} is already installed"));

        return Ok(());
    }
    deps.say(&format!(
        "installing {PACKAGE_NAME}@{target} (installed: {})",
        before.unwrap_or("none")
    ));
    stdout_of(
        deps,
        &["pnpm", "add", "-g", &format!("{PACKAGE_NAME}@{target}")],
    )?;

    Ok(())
}

/// The install at the target version, the one this run added when there is one.
fn chosen_install<'found>(
    installs: &'found [Install],
    previous: &[Install],
    target: &str,
    global_root: &Path,
) -> Res<&'found Install> {
    let at_target: Vec<&Install> = installs
        .iter()
        .filter(|found| found.version == target)
        .collect();
    let is_new = |found: &Install| {
        !previous
            .iter()
            .any(|old| old.link == found.link && old.real == found.real)
    };

    at_target
        .iter()
        .find(|found| is_new(found))
        .or_else(|| at_target.first())
        .copied()
        .ok_or_else(|| {
            let looked: Vec<String> = install_candidates(global_root)
                .iter()
                .map(|path| path.display().to_string())
                .collect();

            Fail(format!(
                "pnpm reported success, but no {PACKAGE_NAME}@{target} is under {} (looked in {}); check 'pnpm root -g' and 'pnpm ls -g'",
                global_root.display(),
                looked.join(", ")
            ))
        })
}

/// Run the closing checks with the overbridge CLI: the mods list and the root config.
fn closing_checks(deps: &Deps<'_>, setup: &Setup<'_>) -> bool {
    let root_config = setup.root_config.to_string_lossy();
    let checks: [Vec<&str>; 2] = [
        vec!["mods", "ls"],
        vec!["config", "check", root_config.as_ref()],
    ];

    checks
        .iter()
        .map(|args| {
            let cmd: Vec<&str> = setup
                .cli
                .iter()
                .map(String::as_str)
                .chain(args.iter().copied())
                .collect();
            let run = deps.run(&cmd, Some(setup.root));
            let shown: Vec<&str> = std::iter::once("overbridge")
                .chain(args.iter().copied())
                .collect();

            deps.say(&if run.ok {
                run.combined()
            } else {
                command_failure(&shown, &run)
            });

            run.ok
        })
        .collect::<Vec<bool>>()
        .iter()
        .all(|passed| *passed)
}

/// `upgrade [version]`: the exit code.
pub(crate) fn upgrade(deps: &Deps<'_>, setup: &Setup<'_>, requested: Option<&str>) -> Res<i32> {
    let root_text = stdout_of(deps, &["pnpm", "root", "-g"])?;
    let global_root = PathBuf::from(last_line(&root_text));
    let previous = find_installs(&global_root);
    let target = target_version(deps, requested)?;

    install_release(deps, &target, &previous)?;
    let installs = find_installs(&global_root);
    let installed = chosen_install(&installs, &previous, &target, &global_root)?;

    for other in installs.iter().filter(|found| found.real != installed.real) {
        deps.say(&format!(
            "warning: another {PACKAGE_NAME}@{} is installed at {}; using {}",
            other.version,
            other.link.display(),
            installed.link.display()
        ));
    }
    let pkg = installed.real.as_path();

    repoint_plugins(deps, pkg)?;
    clear_shadowing(deps, setup, pkg)?;
    let passed = closing_checks(deps, setup);

    if let Some(running) = setup.running.filter(|dir| *dir != pkg) {
        deps.say(&format!(
            "warning: this overbridge runs from {}, not the pnpm install at {}; put the pnpm one first on PATH, or update the other install its own way",
            running.display(),
            pkg.display()
        ));
    }
    deps.say(&format!(
        "overbridge {} -> {target}. Restart running Claude sessions: they still load the plugins from the previous folder.",
        previous.first().map_or("none", |found| found.version.as_str())
    ));

    Ok(i32::from(!passed))
}
