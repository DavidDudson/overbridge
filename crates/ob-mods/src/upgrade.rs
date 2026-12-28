//! `upgrade`: update this install the way it was made, point Claude's plugin marketplace at it, run the new
//! binary's `migrate` and check the result.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::deps::Deps;
use crate::fail::{Fail, Res};
use crate::release;
use crate::runner::Run;
use crate::shadow::remove_shadowing;

pub(crate) const USAGE: &str = "usage: overbridge upgrade [<version>]";

#[derive(Debug, Clone, Copy)]
pub(crate) struct Setup<'setup> {
    /// The working folder for the new CLI's checks.
    pub(crate) root: &'setup Path,
    pub(crate) root_config: &'setup Path,
    /// This binary, symlinks resolved.
    pub(crate) exe: &'setup Path,
    /// This binary's version.
    pub(crate) version: &'setup str,
    /// Why this process may not change the user's mods or config.
    pub(crate) agent: Option<&'setup str>,
    /// Names a mod folder moved aside and the download folder.
    pub(crate) stamp: &'setup str,
    /// From the root config's `bundled-mods`.
    pub(crate) bundled_enabled: bool,
}

/// How this binary was installed.
#[derive(Debug, PartialEq, Eq)]
enum Kind<'exe> {
    /// A release archive unpacked into this folder.
    Archive(&'exe Path),
    Homebrew,
    Nix,
    Npm,
    Source,
}

struct Installed {
    /// The package folder holding the plugins.
    package: PathBuf,
    cli: PathBuf,
    version: String,
    /// An older release was asked for.
    downgrade: bool,
}

struct Known {
    name: String,
    source: String,
    path: Option<String>,
    repo: Option<String>,
    url: Option<String>,
}

fn kind(exe: &Path) -> Kind<'_> {
    let has = |name: &str| exe.components().any(|part| part.as_os_str() == name);

    if exe.starts_with("/nix/store") {
        Kind::Nix
    } else if has("Cellar") {
        Kind::Homebrew
    } else if has("node_modules") {
        Kind::Npm
    } else {
        exe.parent()
            .filter(|dir| {
                dir.join("share/overbridge/.claude-plugin/marketplace.json")
                    .is_file()
            })
            .map_or(Kind::Source, Kind::Archive)
    }
}

fn last_line(text: &str) -> &str {
    text.trim().lines().last().unwrap_or_default().trim()
}

fn command_failure(cmd: &[&str], run: &Run) -> String {
    format!("`{}` failed:\n{}", cmd.join(" "), run.combined())
}

pub(crate) fn stdout_of(deps: &Deps<'_>, cmd: &[&str]) -> Res<String> {
    let run = deps.run(cmd, None);

    if run.ok {
        Ok(run.stdout)
    } else {
        Err(Fail(command_failure(cmd, &run)))
    }
}

/// Numbers, then a release before its pre-releases, then pre-release words.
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

/// On failure after `previous` was removed, adds it back so Claude keeps working plugins.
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

fn requested_version(requested: Option<&str>) -> Res<Option<String>> {
    requested
        .map(|asked| {
            let bare = asked.strip_prefix('v').unwrap_or(asked);

            if is_version(bare) {
                Ok(bare.to_owned())
            } else {
                Err(Fail(format!(
                    "'{asked}' is not a version such as 1.2.3. {USAGE}"
                )))
            }
        })
        .transpose()
}

fn clear_shadowing(deps: &Deps<'_>, setup: &Setup<'_>, pkg: &Path) -> Res<()> {
    if !setup.bundled_enabled {
        return Ok(());
    }
    if let Some(refusal) = setup.agent {
        deps.say(&format!(
            "mods left alone: {refusal}. Run 'overbridge upgrade' there to clear user mods that shadow a bundled one."
        ));

        return Ok(());
    }
    for kept in remove_shadowing(deps, &pkg.join("mods"), setup.stamp)? {
        deps.say(&format!(
            "warning: mod {} overrides the bundled {} ({}). Remove it with 'overbridge mods rm {}' to use the bundled one",
            kept.folder, kept.plugin, kept.detail, kept.folder
        ));
    }

    Ok(())
}

fn upgrade_archive(
    deps: &Deps<'_>,
    setup: &Setup<'_>,
    dir: &Path,
    requested: Option<String>,
) -> Res<Installed> {
    let asked = requested.is_some();
    let version = match requested {
        Some(version) => version,
        None => release::latest(deps)?,
    };

    // the latest release is older than a nightly or a build ahead of it
    let older = !asked && semver_order(&version, setup.version) == Ordering::Less;
    let version = if older {
        deps.say(&format!(
            "the latest release, {version}, is older than this one. Name it to downgrade: overbridge upgrade {version}"
        ));
        setup.version.to_owned()
    } else {
        version
    };

    // an `upgrade` from before releases shipped the window installed everything but it
    // a same-version install can lack the window, so reinstall to add it
    let lacks_window = !older && !dir.join("ob-gui").exists();

    if version == setup.version && !lacks_window {
        deps.say(&format!("overbridge {version} is already installed"));
    } else {
        deps.say(&format!(
            "installing overbridge {version} into {}",
            dir.display()
        ));
        release::install(deps, dir, &version, setup.stamp)?;
    }

    Ok(Installed {
        package: dir.join("share/overbridge"),
        cli: dir.join("ob"),
        downgrade: semver_order(&version, setup.version) == Ordering::Less,
        version,
    })
}

/// A `--HEAD` install's keg is named `HEAD-<commit>`.
fn is_head_install(exe: &Path) -> bool {
    exe.components()
        .any(|part| part.as_os_str().to_string_lossy().starts_with("HEAD-"))
}

fn upgrade_homebrew(deps: &Deps<'_>, exe: &Path, requested: Option<&str>) -> Res<Installed> {
    if requested.is_some() {
        return Err(Fail::new(
            "Homebrew installs only the latest release. Run 'overbridge upgrade' with no version",
        ));
    }
    let upgrade: &[&str] = if is_head_install(exe) {
        // without it brew leaves a HEAD install as it is
        &["brew", "upgrade", "--fetch-HEAD", "overbridge"]
    } else {
        &["brew", "upgrade", "overbridge"]
    };
    deps.say(&stdout_of(deps, upgrade)?);
    let listed = stdout_of(deps, &["brew", "list", "--versions", "overbridge"])?;
    let prefix = stdout_of(deps, &["brew", "--prefix", "overbridge"])?;
    let prefix = PathBuf::from(last_line(&prefix));

    Ok(Installed {
        package: prefix.join("libexec/share/overbridge"),
        cli: prefix.join("bin/overbridge"),
        downgrade: false,
        version: listed
            .split_whitespace()
            .last()
            .unwrap_or_default()
            .to_owned(),
    })
}

fn update_install(deps: &Deps<'_>, setup: &Setup<'_>, requested: Option<&str>) -> Res<Installed> {
    let asked = requested_version(requested)?;
    let exe = setup.exe.display();

    match kind(setup.exe) {
        Kind::Archive(dir) => upgrade_archive(deps, setup, dir, asked),
        Kind::Homebrew => upgrade_homebrew(deps, setup.exe, requested),
        Kind::Nix => Err(Fail(format!(
            "Nix manages this overbridge ({exe}). Update your flake input ('nix flake update') and rebuild, or run 'nix profile upgrade overbridge'. Then run 'overbridge migrate'"
        ))),
        Kind::Npm => Err(Fail(format!(
            "overbridge is no longer published to npm ({exe}). Remove that package, then install with Homebrew or a release archive: {}#readme",
            env!("CARGO_PKG_REPOSITORY")
        ))),
        Kind::Source => Err(Fail(format!(
            "{exe} was not installed from a release. Update it the way you built it, then run 'overbridge migrate'"
        ))),
    }
}

/// Runs the CLI at `cli` and prints what it says.
fn new_cli(deps: &Deps<'_>, setup: &Setup<'_>, cli: &Path, args: &[&str]) -> bool {
    let program = cli.to_string_lossy();
    let cmd: Vec<&str> = std::iter::once(program.as_ref())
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
}

/// The new binary's `migrate`, never this process's: only it knows the new migrations.
fn migrate(deps: &Deps<'_>, setup: &Setup<'_>, installed: &Installed) -> bool {
    if installed.downgrade {
        deps.say("downgrade: migrations are not undone");

        return true;
    }
    if setup.agent.is_none() {
        return new_cli(deps, setup, &installed.cli, &["migrate"]);
    }
    deps.say(
        "migrations not applied under an agent. Run 'overbridge migrate' in a terminal. Pending:",
    );

    new_cli(deps, setup, &installed.cli, &["migrate", "--dry-run"])
}

fn closing_checks(deps: &Deps<'_>, setup: &Setup<'_>, cli: &Path) -> bool {
    let root_config = setup.root_config.to_string_lossy();
    let mods = new_cli(deps, setup, cli, &["mods", "ls"]);
    let config = new_cli(deps, setup, cli, &["config", "check", root_config.as_ref()]);

    mods && config
}

/// Returns the exit code.
pub(crate) fn upgrade(deps: &Deps<'_>, setup: &Setup<'_>, requested: Option<&str>) -> Res<i32> {
    let installed = update_install(deps, setup, requested)?;
    let pkg = installed.package.as_path();

    // the new release is installed either way, so a plugin failure still migrates
    let pointed = repoint_plugins(deps, pkg).and_then(|()| clear_shadowing(deps, setup, pkg));
    let migrated = migrate(deps, setup, &installed);
    let checked = closing_checks(deps, setup, &installed.cli);

    deps.say(&format!(
        "overbridge {} -> {}. Restart running Claude sessions to load it.",
        setup.version, installed.version
    ));
    pointed?;

    Ok(i32::from(!(migrated && checked)))
}
