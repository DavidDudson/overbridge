//! Cargo scoping for `check --changed`: changed files map to workspace packages and every package that depends on them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ob_glob::Paths;
use serde_json::Value;

/// What a `check-changed.cargo` command holds in place of its package flags.
const PLACEHOLDER: &str = "{packages}";

/// What a Cargo repo runs per target unless `check-changed.cargo` names its own.
const DEFAULT_COMMANDS: [(&str, &str); 2] = [
    (
        "typecheck",
        "cargo clippy {packages} --all-targets -- -D warnings",
    ),
    ("test", "cargo test {packages}"),
];

/// The commands by target that take `{packages}`: the defaults, each replaced by the repo's own, or dropped when
/// the repo's entry is `None`.
pub(crate) fn commands(configured: BTreeMap<String, Option<String>>) -> BTreeMap<String, String> {
    let mut all: BTreeMap<String, String> = DEFAULT_COMMANDS
        .iter()
        .map(|(target, command)| ((*target).to_owned(), (*command).to_owned()))
        .collect();

    for (target, command) in configured {
        match command {
            Some(command) => all.insert(target, command),
            None => all.remove(&target),
        };
    }

    all
}

const NARROWING: [&str; 15] = [
    "--workspace",
    "--all",
    "--exclude",
    "--test",
    "--lib",
    "--bin",
    "--bins",
    "--example",
    "--examples",
    "--bench",
    "--benches",
    "--doc",
    "--tests",
    "--filterset",
    "--features",
];

const VALUE_FLAGS: [&str; 12] = [
    "--profile",
    "--cargo-profile",
    "--target",
    "--target-dir",
    "--manifest-path",
    "-j",
    "--jobs",
    "--no-tests",
    "--test-threads",
    "--message-format",
    "--color",
    "--config",
];

fn subcommand(words: &[String]) -> Option<(&str, usize)> {
    match words {
        [cargo, ..] if cargo != "cargo" => None,
        [_, first, second, ..] if first == "nextest" && second == "run" => Some(("nextest", 3)),
        [_, first, ..] if matches!(first.as_str(), "test" | "clippy" | "build" | "check") => {
            Some((first, 2))
        }
        _ => None,
    }
}

pub(crate) fn compiles(command: &str) -> bool {
    let words: Vec<String> = command
        .split_whitespace()
        .take(3)
        .map(str::to_owned)
        .collect();

    subcommand(&words).is_some()
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Split {
    pub(crate) label: String,
    pub(crate) words: Vec<String>,
}

struct Scan<'a> {
    packages: Vec<&'a str>,
    kept: Vec<String>,
    at: usize,
}

fn attached(word: &str) -> Option<&str> {
    word.strip_prefix("--package=").or_else(|| {
        word.strip_prefix("-p")
            .map(|rest| rest.trim_start_matches('='))
            .filter(|rest| !rest.is_empty())
    })
}

fn narrows(word: &str) -> bool {
    let flag = word.split_once('=').map_or(word, |(flag, _)| flag);

    !word.starts_with('-')
        || word.starts_with("-E")
        || word.starts_with("-F")
        || NARROWING.contains(&flag)
}

fn scan(flags: &[String]) -> Option<Scan<'_>> {
    let mut packages: Vec<&str> = Vec::new();
    let mut kept: Vec<String> = Vec::new();
    let mut at = None;
    let mut left = flags.iter();

    while let Some(word) = left.next() {
        let package = match attached(word) {
            Some(package) => Some(package),
            None if word == "-p" || word == "--package" => Some(left.next()?.as_str()),
            None => None,
        };

        if let Some(package) = package {
            at.get_or_insert(kept.len());
            if !packages.contains(&package) {
                packages.push(package);
            }
            continue;
        }
        if narrows(word) {
            return None;
        }
        kept.push(word.clone());
        if VALUE_FLAGS.contains(&word.as_str()) {
            kept.push(left.next()?.clone());
        }
    }

    Some(Scan {
        packages,
        kept,
        at: at?,
    })
}

pub(crate) fn split(words: &[String], direct: Option<&BTreeSet<String>>) -> Option<Vec<Split>> {
    let (name, head) = subcommand(words)?;
    let (head, rest) = words.split_at_checked(head)?;
    let end = rest
        .iter()
        .position(|word| word == "--")
        .unwrap_or(rest.len());
    let (flags, tail) = rest.split_at(end);

    if matches!(name, "build" | "check") || !tail.is_empty() && name != "clippy" {
        return None;
    }
    let Scan { packages, kept, at } = scan(flags)?;

    if packages.iter().any(|name| name.contains('*')) {
        return None;
    }
    let (before, after) = kept.split_at(at);
    let with = |label: &str, names: &[&str]| Split {
        label: label.to_owned(),
        words: head
            .iter()
            .chain(before)
            .cloned()
            .chain(
                names
                    .iter()
                    .flat_map(|name| ["-p".to_owned(), (*name).to_owned()]),
            )
            .chain(after.iter().chain(tail).cloned())
            .collect(),
    };
    let (alone, together): (Vec<&str>, Vec<&str>) = packages
        .iter()
        .copied()
        .partition(|name| direct.is_none_or(|direct| direct.contains(*name)));
    let parts: Vec<Split> = alone
        .iter()
        .map(|name| with(name, &[name]))
        .chain((!together.is_empty()).then(|| with("dependents", &together)))
        .collect();

    (parts.len() > 1).then_some(parts)
}

fn changed_in(
    all: &[Package],
    changed: &[String],
    globs: &[(String, Vec<String>)],
) -> BTreeSet<String> {
    changed
        .iter()
        .flat_map(|file| {
            let sits_in = owner(all, file).map(|found| &found.name);
            let maps_to = sits_in.is_none().then(|| mapped(globs, file)).flatten();

            sits_in.into_iter().chain(maps_to.into_iter().flatten())
        })
        .cloned()
        .collect()
}

pub(super) fn direct(
    metadata: &str,
    changed: &[String],
    globs: &[(String, Vec<String>)],
) -> Option<BTreeSet<String>> {
    Some(changed_in(&packages(metadata)?, changed, globs))
}

/// The one command that lists the workspace packages and their path dependencies.
pub(super) const METADATA: [&str; 5] = ["cargo", "metadata", "--no-deps", "--format-version", "1"];

/// The directories a package at the workspace root owns; anything else beside it widens the run.
const ROOT_PACKAGE_DIRS: [&str; 4] = ["src/", "tests/", "benches/", "examples/"];

/// How much of the workspace the changes reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Reach {
    Nothing,
    Packages(BTreeSet<String>),
    /// Everything, with why.
    All(String),
}

/// One workspace package: its folder relative to the root, and the folders of its path dependencies.
#[derive(Debug)]
struct Package {
    name: String,
    dir: String,
    depends_on: Vec<String>,
}

fn relative(path: &str, root: &str) -> Option<String> {
    Path::new(path)
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .map(str::to_owned)
}

fn package(found: &Value, root: &str) -> Option<Package> {
    let manifest = Path::new(found.get("manifest_path")?.as_str()?);
    let depends_on = found
        .get("dependencies")?
        .as_array()?
        .iter()
        .filter_map(|dependency| relative(dependency.get("path")?.as_str()?, root))
        .collect();

    Some(Package {
        name: found.get("name")?.as_str()?.to_owned(),
        dir: relative(manifest.parent()?.to_str()?, root)?,
        depends_on,
    })
}

/// The packages in what `cargo metadata` printed; warnings around the object are skipped.
fn packages(output: &str) -> Option<Vec<Package>> {
    let start = output.find("{\"")?;
    let end = output.rfind('}')?;
    let parsed: Value = serde_json::from_str(output.get(start..=end)?).ok()?;
    let root = parsed.get("workspace_root")?.as_str()?;

    parsed
        .get("packages")?
        .as_array()?
        .iter()
        .map(|found| package(found, root))
        .collect()
}

fn holds(dir: &str, file: &str) -> bool {
    if dir.is_empty() {
        return ROOT_PACKAGE_DIRS
            .iter()
            .any(|owned| file.starts_with(owned));
    }

    file.strip_prefix(dir)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// The package with the deepest folder holding `file`.
fn owner<'all>(all: &'all [Package], file: &str) -> Option<&'all Package> {
    all.iter()
        .filter(|found| holds(&found.dir, file))
        .max_by_key(|found| found.dir.len())
}

/// Add every package that depends, however indirectly, on one already in `reached`.
fn with_dependents(all: &[Package], reached: &mut BTreeSet<String>) {
    let by_dir: BTreeMap<&str, &str> = all
        .iter()
        .map(|found| (found.dir.as_str(), found.name.as_str()))
        .collect();

    loop {
        let more: Vec<String> = all
            .iter()
            .filter(|found| !reached.contains(&found.name))
            .filter(|found| {
                found
                    .depends_on
                    .iter()
                    .filter_map(|dir| by_dir.get(dir.as_str()))
                    .any(|name| reached.contains(*name))
            })
            .map(|found| found.name.clone())
            .collect();

        if more.is_empty() {
            return;
        }
        reached.extend(more);
    }
}

/// The packages `check-changed.reach` names for a file outside every package; none when no glob matches it.
fn mapped<'all>(
    globs: &'all [(String, Vec<String>)],
    file: &'all str,
) -> Option<impl Iterator<Item = &'all String>> {
    let mut matching = globs
        .iter()
        .filter(|(glob, _)| Paths::new(&[glob.as_str()]).is_match(file))
        .peekable();

    matching.peek()?;

    Some(matching.flat_map(|(_, names)| names))
}

/// What a change that reaches everything runs when a full run is not allowed: the packages the changed files sit in or
/// map to, with their dependents, or those packages alone when the dependents make that every package. `None` when the
/// metadata is unreadable.
pub(super) fn narrowed(
    metadata: &str,
    changed: &[String],
    globs: &[(String, Vec<String>)],
) -> Option<BTreeSet<String>> {
    let all = packages(metadata)?;
    let direct = changed_in(&all, changed, globs);
    let mut reached = direct.clone();

    with_dependents(&all, &mut reached);

    Some(if reached.len() == all.len() {
        direct
    } else {
        reached
    })
}

/// What the changed files (relative to the root) reach, given what `cargo metadata` printed.
pub(super) fn reach(metadata: &str, changed: &[String], globs: &[(String, Vec<String>)]) -> Reach {
    if changed.is_empty() {
        return Reach::Nothing;
    }
    let Some(all) = packages(metadata) else {
        return Reach::All("`cargo metadata` printed nothing readable".to_owned());
    };
    let mut reached = BTreeSet::new();

    for file in changed {
        if let Some(found) = owner(&all, file) {
            reached.insert(found.name.clone());
        } else if let Some(names) = mapped(globs, file) {
            reached.extend(names.cloned());
        } else {
            return Reach::All(format!("{file} is in no package"));
        }
    }
    with_dependents(&all, &mut reached);

    if reached.is_empty() {
        return Reach::Nothing;
    }

    if reached.len() == all.len() {
        return Reach::All("every package is reached".to_owned());
    }

    Reach::Packages(reached)
}

/// The command to run for `template`: scoped to the packages reached, or `None` when nothing changed.
/// A run of everything uses the repo's own `full` command, else the template over `--workspace`.
pub(super) fn command(template: &str, reach: &Reach, full: Option<&str>) -> Option<String> {
    match reach {
        Reach::Nothing => None,
        Reach::Packages(names) => {
            let flags: Vec<String> = names.iter().map(|name| format!("-p {name}")).collect();

            Some(template.replace(PLACEHOLDER, &flags.join(" ")))
        }
        Reach::All(_) => Some(full.map_or_else(
            || template.replace(PLACEHOLDER, "--workspace"),
            str::to_owned,
        )),
    }
}
