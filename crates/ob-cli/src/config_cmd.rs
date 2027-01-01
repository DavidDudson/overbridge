//! `overbridge config check|show|get|set`: read the resolved config, or write one value to the root `config.yml`.

use ob_shellview::Vocabulary;
use std::path::{Path, PathBuf};

use ob_config::{
    ConfigError, Json, Layer, ProviderOverrides, Registry, RootLayers, SettingChange,
    app_settings_file, binding_conflicts, check_settings, dead_keys, get_config_value, layers_for,
    load_config_file, load_root_layers, new_conflicts, parse_config_value, parse_yaml,
    provider_overrides, read_app_settings, read_settings, render_value, resolve_config,
    root_layers_beside_app, root_layers_from, set_yaml_value, unknown_key_problem, with_app,
};
use ob_provider::Registry as Providers;

use crate::Outcome;
use crate::env::{Env, absolute, repo_of};
use crate::git::Git;

/// Why a command was refused, worded as the CLI prints it after `overbridge: `.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Refusal(String);

impl Refusal {
    fn of(message: impl std::fmt::Display) -> Self {
        Self(message.to_string())
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<&str> for Refusal {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

const USAGE: &str = "usage: overbridge config check|show|get|set [path]";
const RESOLVE_USAGE: &str = "usage: overbridge config resolve [--repo name] [--owner login] [--file path | --stdin [--label file]]";
const SETTINGS_USAGE: &str = "usage: overbridge config settings [--check <changes as JSON>]";
const CONFIG_LABEL: &str = ob_config::CONFIG_FILE;
const GET_USAGE: &str = "usage: overbridge config get <key> [path]";
const SET_USAGE: &str = "usage: overbridge config set [--repo name] <key> [--] <value>";

/// Run `config <args>`: `args` are the words after `config`.
pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    args: &[&str],
    (sections, providers): (&Registry, Providers),
) -> Outcome {
    let result = match args {
        ["check", rest @ ..] => check(env, git, rest.first().copied(), sections),
        ["show", rest @ ..] => show(env, git, rest, sections),
        ["schema"] => schema(sections),
        ["root"] => root(env, providers),
        ["resolve", rest @ ..] => resolve(env, rest),
        ["get"] => Err(GET_USAGE.into()),
        ["get", key, rest @ ..] => get(env, git, key, rest.first().copied()),
        ["set", rest @ ..] => set(env, rest),
        ["settings"] => settings(env, sections),
        ["settings", "--check", changes] => check_batch(env, sections, changes),
        ["settings", ..] => Err(SETTINGS_USAGE.into()),
        _ => Err(USAGE.into()),
    };

    match result {
        Ok(done) => done,
        Err(Refusal(message)) => Outcome::Failed(message),
    }
}

/// The config file a path names, and the repo and owner it is in.
struct Target {
    file: PathBuf,
    repo: Option<String>,
    owner: Option<String>,
}

fn target(
    env: &Env,
    git: &dyn Git,
    layers: &RootLayers,
    arg: Option<&str>,
) -> Result<Target, Refusal> {
    let given = arg.map_or_else(
        || git.toplevel(&env.cwd).unwrap_or_else(|| env.cwd.clone()),
        |part| absolute(&env.cwd, Path::new(part)),
    );
    let (file, folder) = if given.is_file() {
        let folder = given
            .parent()
            .map_or_else(|| given.clone(), Path::to_path_buf);

        (given, folder)
    } else {
        (given.join(ob_config::CONFIG_FILE), given)
    };
    let repo = repo_of(&env.root, &folder);
    let owner = match repo.as_deref() {
        Some(name) => crate::repos::owner_of(env, layers.to_json(), name)
            .ok_or_else(|| Refusal::of("cannot read repos.toml"))?,
        None => None,
    };

    Ok(Target { file, repo, owner })
}

/// What detecting the providers of one worktree reads from config.
#[derive(Debug)]
pub struct ProviderConfig {
    pub dir: PathBuf,
    pub config: Json,
    pub overrides: ProviderOverrides,
}

/// The resolved config and `providers` entries of the checkout at `arg`, or of the working folder.
///
/// # Errors
/// The path does not exist, or the root or repo config does not load.
pub fn provider_config(
    env: &Env,
    git: &dyn Git,
    arg: Option<&str>,
) -> Result<ProviderConfig, String> {
    let given = arg.map(|part| absolute(&env.cwd, Path::new(part)));

    if let Some(missing) = given.as_ref().filter(|path| !path.exists()) {
        return Err(format!("no such path: {}", missing.display()));
    }

    // a folder inside a checkout means that checkout
    let top = given
        .filter(|path| path.is_dir())
        .and_then(|path| git.toplevel(&path))
        .and_then(|top| top.to_str().map(str::to_owned));
    let arg = top.as_deref().or(arg);
    let read = || {
        let layers = root_layers(env)?;
        let found = target(env, git, &layers, arg)?;
        let config = resolved(&layers, &found)?;
        let raw = std::fs::read_to_string(&found.file)
            .ok()
            .map(|text| parse_yaml(&text, &found.file.display().to_string()))
            .transpose()
            .map_err(|error| failure(&error))?;
        let overrides = provider_overrides(
            raw.as_ref(),
            found.repo.as_deref(),
            &layers,
            found.owner.as_deref(),
        );
        let dir = found
            .file
            .parent()
            .map_or_else(|| env.cwd.clone(), Path::to_path_buf);

        Ok(ProviderConfig {
            dir,
            config,
            overrides,
        })
    };

    read().map_err(|refusal: Refusal| refusal.to_string())
}

fn root_file(env: &Env) -> PathBuf {
    env.root.join(ob_config::ROOT_CONFIG_FILE)
}

fn failure(error: &ConfigError) -> Refusal {
    match error {
        ConfigError::Defer(why) => Refusal::of(format!("cannot judge this config: {why}")),
        ConfigError::Rejected(text) | ConfigError::Yaml(text) | ConfigError::Io(text) => {
            Refusal::of(text)
        }
    }
}

fn root_layers(env: &Env) -> Result<RootLayers, Refusal> {
    load_root_layers(&root_file(env), env.vocabulary).map_err(|error| failure(&error))
}

fn resolved(layers: &RootLayers, found: &Target) -> Result<Json, Refusal> {
    load_config_file(
        &found.file,
        found.repo.as_deref(),
        layers,
        found.owner.as_deref(),
    )
    .map_err(|error| failure(&error))
}

fn get(env: &Env, git: &dyn Git, key: &str, arg: Option<&str>) -> Result<Outcome, Refusal> {
    let layers = root_layers(env)?;
    let found = target(env, git, &layers, arg)?;
    let config = resolved(&layers, &found)?;

    get_config_value(&config, key)
        .map(|value| Outcome::Done(format!("{}\n", render_value(&value))))
        .ok_or_else(|| Refusal::of(format!("{key} is not set")))
}

/// The section layers of a target: the root config's top level, its owner and repo layers, the repo's own
/// file, then the environment. Empty when no section is registered.
fn section_layers(env: &Env, sections: &Registry, found: &Target) -> Vec<Layer> {
    if sections.is_empty() {
        return Vec::new();
    }

    let read = |file: &Path| {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|text| parse_yaml(&text, &file.display().to_string()).ok())
    };
    let root = root_file(env);
    let top = read(&root);
    let own = if found.file == root {
        None
    } else {
        read(&found.file)
    };
    let mut layers = layers_for(
        top.as_ref(),
        found.owner.as_deref(),
        found.repo.as_deref(),
        own.as_ref(),
    );

    layers.extend(
        sections.env_layers(&|name| std::env::var(name).ok().filter(|text| !text.is_empty())),
    );
    // A broken app file already failed `root_layers`.
    let app = read_app_settings(&root).ok().flatten();
    with_app(layers, app.as_ref(), found.repo.as_deref())
}

/// `config settings`: every setting with its source, as one JSON line. obd serves it to the Settings screen.
fn settings(env: &Env, sections: &Registry) -> Result<Outcome, Refusal> {
    let report = read_settings(
        &root_file(env),
        sections,
        &|name| std::env::var(name).ok().filter(|text| !text.is_empty()),
        env.vocabulary,
    )
    .map_err(|error| failure(&error))?;
    let text = serde_json::to_string(&report).map_err(Refusal::of)?;

    Ok(Outcome::Done(format!("{text}\n")))
}

/// `config settings --check`: whether a batch of changes would save. It writes nothing; only obd saves, for a person.
fn check_batch(env: &Env, sections: &Registry, text: &str) -> Result<Outcome, Refusal> {
    let changes: Vec<SettingChange> = serde_json::from_str(text).map_err(Refusal::of)?;
    let changes: Vec<_> = changes.iter().map(SettingChange::borrowed).collect();

    check_settings(&root_file(env), (sections, env.vocabulary), &changes).map_err(Refusal::of)?;

    Ok(Outcome::Done(String::new()))
}

/// `config root`: the root config's layers as one JSON line.
fn root(env: &Env, providers: Providers) -> Result<Outcome, Refusal> {
    let layers = root_layers(env)?.with_require_check(&providers.require_check());
    let text = serde_json::to_string(layers.to_json()).map_err(Refusal::of)?;

    Ok(Outcome::Done(format!("{text}\n")))
}

/// `config resolve [--repo name] [--owner login] [--stdin [--label file]]`: the config for a repo from the root layers
/// and, with `--stdin`, a repo file read from standard input, as one JSON line. Without `--owner` the owner is the one
/// `repos.toml` names for the repo.
fn resolve(env: &Env, rest: &[&str]) -> Result<Outcome, Refusal> {
    let mut words = rest.iter().copied();
    let (mut repo, mut owner, mut label, mut stdin) = (None, None, CONFIG_LABEL, false);
    let mut file: Option<PathBuf> = None;

    while let Some(word) = words.next() {
        match word {
            "--repo" => repo = words.next(),
            "--owner" => owner = words.next().map(str::to_lowercase),
            "--label" => label = words.next().unwrap_or(CONFIG_LABEL),
            "--stdin" => stdin = true,
            "--file" => file = words.next().map(PathBuf::from),
            _ => return Err(RESOLVE_USAGE.into()),
        }
    }

    let layers = root_layers(env)?;
    let named = file.as_ref().map(|path| path.display().to_string());
    let raw = if let Some(path) = &file {
        label = named.as_deref().unwrap_or(label);
        match std::fs::read_to_string(path) {
            Ok(text) => Some(parse_yaml(&text, label).map_err(|error| failure(&error))?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(Refusal::of(format!("{label}: {error}"))),
        }
    } else if stdin {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(Refusal::of)?;
        Some(parse_yaml(&text, label).map_err(|error| failure(&error))?)
    } else {
        None
    };

    if owner.is_none()
        && let Some(name) = repo
    {
        owner = crate::repos::owner_of(env, layers.to_json(), name)
            .ok_or_else(|| Refusal::of("cannot read repos.toml"))?;
    }

    let config = resolve_config(raw.as_ref(), repo, label, &layers, owner.as_deref())
        .map_err(|error| failure(&error))?;
    let text = serde_json::to_string(&config).map_err(Refusal::of)?;

    Ok(Outcome::Done(format!("{text}\n")))
}

fn schema(sections: &Registry) -> Result<Outcome, Refusal> {
    let text = serde_json::to_string_pretty(&sections.schema_fragment()).map_err(Refusal::of)?;

    Ok(Outcome::Done(format!("{text}\n")))
}

fn show(env: &Env, git: &dyn Git, rest: &[&str], sections: &Registry) -> Result<Outcome, Refusal> {
    let with_sources = rest.contains(&"--sources");
    let arg = rest.iter().copied().find(|word| *word != "--sources");
    let layers = root_layers(env)?;
    let found = target(env, git, &layers, arg)?;
    let mut config = resolved(&layers, &found)?;
    let effective = sections.effective(&section_layers(env, sections, &found));
    let present: Vec<String> = [
        found.file.clone(),
        root_file(env),
        app_settings_file(&root_file(env)),
    ]
    .iter()
    .filter(|file| file.exists())
    .map(|file| file.display().to_string())
    .collect();
    let note = if present.is_empty() {
        format!("{} not found; showing defaults", found.file.display())
    } else {
        format!("from {}", present.join(" + "))
    };
    if with_sources {
        return Ok(Outcome::Logged {
            stdout: effective.render_sources(),
            stderr: format!("{note}\n"),
        });
    }

    if let (false, Json::Object(map)) = (sections.is_empty(), &mut config) {
        map.insert("sections".into(), effective.value().clone());
    }

    let text = serde_json::to_string_pretty(&config).map_err(Refusal::of)?;

    Ok(Outcome::Logged {
        stdout: format!("{text}\n"),
        stderr: format!("{note}\n"),
    })
}

fn conflict_lines(file: &Path, lines: &[String]) -> String {
    let body: Vec<String> = lines.iter().map(|line| format!("  {line}")).collect();

    format!("{}:\n{}", file.display(), body.join("\n"))
}

fn check(
    env: &Env,
    git: &dyn Git,
    arg: Option<&str>,
    sections: &Registry,
) -> Result<Outcome, Refusal> {
    let root = root_file(env);
    let layers = root_layers(env)?;
    let found = target(env, git, &layers, arg)?;

    if found.file == root {
        if !root.exists() {
            return Err(format!("{} does not exist", root.display()).into());
        }

        let conflicts = binding_conflicts(layers.to_json().get("bindings"));

        if !conflicts.is_empty() {
            return Err(conflict_lines(&root, &conflicts).into());
        }

        let problems = sections.problems(&section_layers(env, sections, &found));

        if !problems.is_empty() {
            return Err(conflict_lines(&root, &problems).into());
        }

        let mut notes = dead_key_notes(&root);
        let app = app_settings_file(&root);
        let files = [Some(root), Some(app).filter(|app| app.exists())]
            .into_iter()
            .flatten()
            .map(|file| file.display().to_string())
            .collect::<Vec<_>>()
            .join(" + ");

        notes.push(format!("{files}: ok"));

        return Ok(logged(&notes.join("\n")));
    }

    let present: Vec<String> = [found.file.clone(), root.clone(), app_settings_file(&root)]
        .iter()
        .filter(|file| file.exists())
        .map(|file| file.display().to_string())
        .collect();

    if present.is_empty() {
        return Err(format!("{} does not exist", found.file.display()).into());
    }

    let config = resolved(&layers, &found)?;
    let mut notes = dead_key_notes(&root);

    if root.exists() {
        for line in binding_conflicts(layers.to_json().get("bindings")) {
            notes.push(format!(
                "warning: {}: {line}. It is ignored",
                root.display()
            ));
        }
    }

    for line in class_name_problems(&config) {
        notes.push(format!(
            "warning: {line}. It falls back to the default class"
        ));
    }

    if sets_root_only_timeout(&found.file) {
        notes.push(format!(
            "warning: {}: check-queue.timeout-seconds is ignored. Only the root config.yml sets the check time limit",
            found.file.display()
        ));
    }

    let problems = sections.problems(&section_layers(env, sections, &found));

    if !problems.is_empty() {
        return Err(conflict_lines(&found.file, &problems).into());
    }

    notes.push(format!("{}: ok", present.join(" + ")));

    Ok(logged(&notes.join("\n")))
}

/// One warning per key the root config sets that nothing reads.
fn dead_key_notes(root: &Path) -> Vec<String> {
    let name = root.display().to_string();

    std::fs::read_to_string(root)
        .ok()
        .and_then(|text| parse_yaml(&text, &name).ok())
        .iter()
        .flat_map(dead_keys)
        .map(|key| format!("warning: {name}: {key} is no longer read. Delete it"))
        .collect()
}

fn logged(stderr: &str) -> Outcome {
    Outcome::Logged {
        stdout: String::new(),
        stderr: format!("{stderr}\n"),
    }
}

/// Whether a repo file sets `check-queue.timeout-seconds`, which only the root config may set; loading ignores it.
fn sets_root_only_timeout(file: &Path) -> bool {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| parse_yaml(&text, &file.display().to_string()).ok())
        .is_some_and(|raw| {
            raw.get("check-queue")
                .and_then(|queue| queue.get("timeout-seconds"))
                .is_some()
        })
}

/// `check-queue.priority` and each `priority-rules` entry that name a class the root config does not list.
fn class_name_problems(config: &Json) -> Vec<String> {
    let queue = config.get("checkQueue");
    let classes: Vec<&str> = queue
        .and_then(|found| found.get("classes"))
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|class| class.get("name").and_then(Json::as_str))
        .collect();
    let known = format!(
        "priority-classes in the root config.yml lists {}",
        classes.join(", ")
    );
    let mut out = Vec::new();

    if let Some(name) = queue
        .and_then(|found| found.get("priority"))
        .and_then(Json::as_str)
        .filter(|name| !classes.contains(name))
    {
        out.push(format!(
            "check-queue.priority: unknown class \"{name}\" ({known})"
        ));
    }

    let rules = queue
        .and_then(|found| found.get("priorityRules"))
        .and_then(Json::as_array)
        .into_iter()
        .flatten();

    for (at, rule) in rules.enumerate() {
        if let Some(name) = rule
            .get("priority")
            .and_then(Json::as_str)
            .filter(|name| !classes.contains(name))
        {
            out.push(format!(
                "check-queue.priority-rules[{at}].priority: unknown class \"{name}\" ({known})"
            ));
        }
    }

    out
}

const AGENT_REFUSAL: &str =
    "config set changes the root config.yml, which is for the user. Ask them to run it";

/// `--repo name` anywhere before a `--`, and the words left once it is taken out.
fn split_repo<'a>(args: &[&'a str]) -> (Option<&'a str>, Vec<&'a str>) {
    let cut = args
        .iter()
        .position(|word| *word == "--")
        .unwrap_or(args.len());
    let (head, tail) = args.split_at(cut);
    let at = head.iter().position(|word| *word == "--repo");
    let (before, from) = head.split_at(at.unwrap_or(head.len()));

    match from {
        [_, name, after @ ..] => (
            Some(*name),
            before.iter().chain(after).chain(tail).copied().collect(),
        ),
        _ => (None, args.to_vec()),
    }
}

fn nonempty_var(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| !value.is_empty())
}

fn set(env: &Env, args: &[&str]) -> Result<Outcome, Refusal> {
    let (repo, rest) = split_repo(args);
    let rest = match rest.as_slice() {
        [key, "--", value] | [key, value] if *key != "--" => [*key, *value],
        _ => return Err(SET_USAGE.into()),
    };

    let in_overbridge =
        env.name.as_deref().is_some_and(|name| !name.is_empty()) || nonempty_var("OVERBRIDGE_TAB");

    if nonempty_var("CLAUDECODE") && in_overbridge {
        return Err(AGENT_REFUSAL.into());
    }

    write_value(env, rest[0], rest[1], repo)
}

fn write_value(
    env: &Env,
    key: &str,
    value_text: &str,
    repo: Option<&str>,
) -> Result<Outcome, Refusal> {
    let mut path: Vec<&str> = repo.map_or_else(Vec::new, |name| vec!["repos", name]);

    path.extend(key.split('.'));

    let shown = path.join(".");

    if let Some(problem) = unknown_key_problem(&path) {
        return Err(format!(
            "{shown}: {problem}. See config.schema.json for the keys config.yml takes."
        )
        .into());
    }

    let mut notes: Vec<String> = Vec::new();

    if let Some(name) = repo {
        notes.extend(unregistered_warning(env, name));
    }

    let configured = root_file(env);
    let folder = configured.parent().unwrap_or(&env.root);

    if !folder.exists() {
        return Err(format!(
            "{} does not exist. Run overbridge init first",
            folder.display()
        )
        .into());
    }

    let file = std::fs::canonicalize(&configured).unwrap_or(configured);
    let before = std::fs::read_to_string(&file).unwrap_or_default();
    let value = parse_config_value(value_text);
    let after = set_yaml_value(&before, &path, &value)
        .map_err(|why| Refusal::of(format!("{}: {why}", file.display())))?;
    let name = file.display().to_string();
    let beside = root_file(env);
    let had = bindings_of(&before, &beside, env.vocabulary);
    let parsed = parse_yaml(&after, &name)
        .map_err(|error| Refusal::of(format!("not written: {}", failure(&error))))?;
    let layers = root_layers_from(Some(&parsed), &name, env.vocabulary)
        .map_err(|error| Refusal::of(format!("not written: {}", failure(&error))))?;
    let merged = root_layers_beside_app(Some(&parsed), &beside, env.vocabulary).unwrap_or(layers);
    let clashes = new_conflicts(had.as_ref(), merged.to_json().get("bindings"));

    if !clashes.is_empty() {
        return Err(format!("not written: {}", conflict_lines(&file, &clashes)).into());
    }

    let mode = std::fs::metadata(&file).ok().map(|meta| {
        use std::os::unix::fs::PermissionsExt as _;

        meta.permissions().mode() & 0o777
    });
    let written = mode.map_or_else(
        || ob_fs::write_atomic(&file, after.as_bytes()),
        |bits| ob_fs::write_atomic_mode(&file, after.as_bytes(), bits),
    );

    written.map_err(Refusal::of)?;
    notes.push(format!("{}: {shown} = {value}", file.display()));

    Ok(logged(&notes.join("\n")))
}

/// The `bindings` of the root config as it stands, or none when it is empty or does not load.
fn bindings_of(text: &str, root: &Path, vocabulary: Vocabulary) -> Option<Json> {
    let parsed = if text.is_empty() {
        None
    } else {
        Some(parse_yaml(text, &root.display().to_string()).ok()?)
    };
    let layers = root_layers_beside_app(parsed.as_ref(), root, vocabulary).ok()?;

    layers.to_json().get("bindings").cloned()
}

/// A warning when `repo` is not in `repos.toml`, or when that file cannot be read.
fn unregistered_warning(env: &Env, repo: &str) -> Option<String> {
    let text = match std::fs::read_to_string(env.root.join("repos.toml")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Some(format!(
                "warning: could not read repos.toml to check '{repo}': {error}"
            ));
        }
    };
    let Ok(data) = toml::from_str::<toml::Table>(&text) else {
        return Some(format!(
            "warning: could not read repos.toml to check '{repo}': invalid TOML"
        ));
    };
    let known = data
        .get("repos")
        .and_then(toml::Value::as_table)
        .is_some_and(|repos| repos.contains_key(repo));

    (!known).then(|| {
        format!("warning: '{repo}' is not in repos.toml, so repos.{repo} applies to nothing yet")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Cli;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    type Fallible = Result<(), Box<dyn std::error::Error>>;

    struct Root {
        dir: tempfile::TempDir,
        env: Env,
    }

    impl Root {
        fn new(config: Option<&str>) -> Result<Self, std::io::Error> {
            let dir = tempfile::tempdir()?;
            let root = std::fs::canonicalize(dir.path())?;

            if let Some(text) = config {
                std::fs::write(root.join("config.yml"), text)?;
            }

            let env = Env {
                root: root.clone(),
                cwd: root,
                name: None,
                vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
            };

            Ok(Self { dir, env })
        }

        fn worktree(&self, repo: &str, config: Option<&str>) -> Result<String, std::io::Error> {
            let path = self.env.root.join("ws1").join(repo);

            std::fs::create_dir_all(&path)?;

            if let Some(text) = config {
                std::fs::write(path.join("overbridge.yml"), text)?;
            }

            Ok(path.display().to_string())
        }

        fn root_text(&self) -> String {
            std::fs::read_to_string(self.dir.path().join("config.yml")).unwrap_or_default()
        }
    }

    fn run_words(root: &Root, words: &[&str]) -> Outcome {
        run(
            &root.env,
            &Cli,
            words,
            (&Registry::default(), ob_provider::registry![]),
        )
    }

    fn stderr_of(outcome: Outcome) -> String {
        match outcome {
            Outcome::Logged { stderr, .. } => stderr,
            Outcome::Failed(message) => format!("failed: {message}"),
            Outcome::Done(text) => format!("done: {text}"),
            Outcome::Fallback => "fallback".to_owned(),
        }
    }

    #[rstest]
    #[case("commands.test", "root-test\n")]
    #[case("x-acme.squad", "B\n")]
    fn get_reads_through_the_root_layers(#[case] key: &str, #[case] want: &str) -> Fallible {
        let root = Root::new(Some(
            "repos:\n  app:\n    commands: { test: root-test }\n    x-acme: { squad: B }\n",
        ))?;
        let dir = root.worktree("app", None)?;

        assert_eq!(
            run_words(&root, &["get", key, &dir]),
            Outcome::Done(want.to_owned())
        );

        Ok(())
    }

    #[test]
    fn root_prints_the_layers_as_one_json_line() -> Fallible {
        let root = Root::new(Some(
            "defaults:\n  ide: zed\nrepos:\n  app:\n    commands: { test: t }\n",
        ))?;

        let Outcome::Done(text) = run_words(&root, &["root"]) else {
            return Err("root did not answer".into());
        };
        let layers: Json = serde_json::from_str(&text)?;

        assert_eq!(
            (
                text.lines().count(),
                layers["repos"]["app"]["commands"]["test"].clone(),
                layers["agent"].clone(),
                layers["guard"]["requireCheck"].clone()
            ),
            (
                1,
                Json::from("t"),
                Json::from("claude"),
                Json::Array(Vec::new())
            )
        );

        Ok(())
    }

    #[test]
    fn resolve_layers_the_repo_over_the_root_defaults() -> Fallible {
        let root = Root::new(Some(
            "defaults:\n  ide: zed\nrepos:\n  app:\n    commands: { test: t }\n",
        ))?;

        let Outcome::Done(text) = run_words(&root, &["resolve", "--repo", "app"]) else {
            return Err("resolve did not answer".into());
        };
        let config: Json = serde_json::from_str(&text)?;

        assert_eq!(
            (
                config["commands"]["test"].clone(),
                config["ide"]["name"].clone()
            ),
            (Json::from("t"), Json::from("zed"))
        );

        Ok(())
    }

    #[test]
    fn resolve_refuses_an_unknown_flag() -> Fallible {
        let root = Root::new(None)?;

        assert_eq!(
            run_words(&root, &["resolve", "--nope"]),
            Outcome::Failed(RESOLVE_USAGE.to_owned())
        );

        Ok(())
    }

    #[test]
    fn check_covers_the_repo_file_and_the_root_config() -> Fallible {
        let root = Root::new(Some("defaults:\n  ide: zed\n"))?;
        let dir = root.worktree("app", Some("commands: { test: t }\n"))?;
        let bare = root.worktree("bare", None)?;
        let file = root.env.root.join("config.yml").display().to_string();

        assert_eq!(
            [
                stderr_of(run_words(&root, &["check", &dir])),
                stderr_of(run_words(&root, &["check", &file])),
                stderr_of(run_words(&root, &["check", &bare])),
            ],
            [
                format!("{dir}/overbridge.yml + {file}: ok\n"),
                format!("{file}: ok\n"),
                format!("{file}: ok\n"),
            ]
        );

        Ok(())
    }

    #[test]
    fn a_taken_binding_key_fails_the_root_check_and_only_warns_in_a_repo() -> Fallible {
        let root = Root::new(Some(
            "bindings:\n  prs:\n    m: { label: mine, run: x }\n    N: { label: note, run: x }\n",
        ))?;
        let dir = root.worktree("app", Some("commands: { test: t }\n"))?;
        let file = root.env.root.join("config.yml").display().to_string();
        let clash = "bindings.prs.m: 'm' is taken by merge in the PRs pane";

        assert_eq!(
            run_words(&root, &["check", &file]),
            Outcome::Failed(format!("{file}:\n  {clash}"))
        );
        assert_eq!(
            stderr_of(run_words(&root, &["check", &dir])),
            format!("warning: {file}: {clash}. It is ignored\n{dir}/overbridge.yml + {file}: ok\n")
        );

        Ok(())
    }

    #[test]
    fn a_dead_key_loads_and_is_named() -> Fallible {
        let root = Root::new(Some(
            "tmux-conf: ~/t.conf\nmux: { hidden-poll: 2m }\nbindings: { sidebar: {} }\n",
        ))?;
        let dir = root.worktree("app", Some("commands: { test: t }\n"))?;
        let file = root.env.root.join("config.yml").display().to_string();
        let notes = format!(
            "warning: {file}: tmux-conf is no longer read. Delete it\nwarning: {file}: mux is no longer read. Delete it\nwarning: {file}: bindings.sidebar is no longer read. Delete it\n"
        );

        assert_eq!(
            [
                stderr_of(run_words(&root, &["check", &file])),
                stderr_of(run_words(&root, &["check", &dir])),
            ],
            [
                format!("{notes}{file}: ok\n"),
                format!("{notes}{dir}/overbridge.yml + {file}: ok\n"),
            ]
        );

        Ok(())
    }

    #[test]
    fn free_bindings_say_nothing() -> Fallible {
        let root = Root::new(Some(
            "bindings:\n  prs:\n    C: { label: copy link, run: x }\n",
        ))?;
        let dir = root.worktree("app", Some("commands: { test: t }\n"))?;
        let file = root.env.root.join("config.yml").display().to_string();

        assert_eq!(
            stderr_of(run_words(&root, &["check", &file])),
            format!("{file}: ok\n")
        );
        assert!(!stderr_of(run_words(&root, &["check", &dir])).contains("warning"));

        Ok(())
    }

    #[test]
    fn check_fails_when_neither_file_exists() -> Fallible {
        let root = Root::new(None)?;
        let dir = root.worktree("app", None)?;
        let file = root.env.root.join("config.yml").display().to_string();

        assert_eq!(
            [
                run_words(&root, &["check", &dir]),
                run_words(&root, &["check", &file])
            ],
            [
                Outcome::Failed(format!("{dir}/overbridge.yml does not exist")),
                Outcome::Failed(format!("{file}/overbridge.yml does not exist")),
            ]
        );

        Ok(())
    }

    #[test]
    fn a_repo_file_that_sets_the_root_only_timeout_is_warned_about() -> Fallible {
        let root = Root::new(Some("defaults:\n  ide: zed\n"))?;
        let dir = root.worktree("app", Some("check-queue:\n  timeout-seconds: 5\n"))?;
        let file = root.env.root.join("config.yml").display().to_string();

        assert_eq!(
            stderr_of(run_words(&root, &["check", &dir])),
            format!(
                "warning: {dir}/overbridge.yml: check-queue.timeout-seconds is ignored. Only the root config.yml sets the check time limit\n{dir}/overbridge.yml + {file}: ok\n"
            )
        );

        Ok(())
    }

    #[rstest]
    #[case("defaults.ide", "zed", "\"zed\"", "defaults:\n  ide: zed\n")]
    #[case(
        "defaults.commands.test",
        "bun test",
        "\"bun test\"",
        "defaults:\n  ide: vscode\n  commands:\n    test: bun test\n"
    )]
    fn set_writes_one_key_and_keeps_the_rest(
        #[case] key: &str,
        #[case] value: &str,
        #[case] shown: &str,
        #[case] want: &str,
    ) -> Fallible {
        let root = Root::new(Some("defaults:\n  ide: vscode\n"))?;
        let note = match write_value(&root.env, key, value, None) {
            Ok(Outcome::Logged { stderr, .. }) => stderr,
            other => format!("{other:?}"),
        };

        assert!(note.ends_with(&format!("{key} = {shown}\n")), "{note}");

        assert_eq!(root.root_text(), want);

        Ok(())
    }

    #[rstest]
    #[case(
        "defualts.ide",
        "defualts.ide: unknown key 'defualts' (did you mean 'defaults'?). See config.schema.json for the keys config.yml takes."
    )]
    #[case(
        "defaults.idee",
        "defaults.idee: unknown key 'idee' under defaults (did you mean 'ide'?). See config.schema.json for the keys config.yml takes."
    )]
    fn set_refuses_an_unknown_key_and_writes_nothing(
        #[case] key: &str,
        #[case] message: &str,
    ) -> Fallible {
        let root = Root::new(Some("defaults:\n  ide: vscode\n"))?;

        assert_eq!(
            write_value(&root.env, key, "x", None)
                .err()
                .map(|refusal| refusal.to_string())
                .as_deref(),
            Some(message)
        );
        assert_eq!(root.root_text(), "defaults:\n  ide: vscode\n");

        Ok(())
    }

    #[test]
    fn set_refuses_a_binding_that_takes_a_used_key() -> Fallible {
        let root = Root::new(Some("defaults:\n  ide: vscode\n"))?;
        let result = write_value(&root.env, "bindings.prs.m", "{label: x, run: y}", None);

        assert!(
            result
                .err()
                .map(|refusal| refusal.to_string())
                .is_some_and(|message| {
                    message.starts_with("not written: ")
                        && message.contains("bindings.prs.m: 'm' is taken by")
                }),
        );
        assert_eq!(root.root_text(), "defaults:\n  ide: vscode\n");

        Ok(())
    }

    #[test]
    fn set_under_repo_warns_about_an_unregistered_repo() -> Fallible {
        let root = Root::new(Some("defaults:\n  ide: vscode\n"))?;
        let note = match write_value(&root.env, "ide", "zed", Some("web")) {
            Ok(Outcome::Logged { stderr, .. }) => stderr,
            other => format!("{other:?}"),
        };

        assert!(
            note.starts_with(
                "warning: 'web' is not in repos.toml, so repos.web applies to nothing yet\n"
            ),
            "{note}"
        );
        assert_eq!(
            root.root_text(),
            "defaults:\n  ide: vscode\nrepos:\n  web:\n    ide: zed\n"
        );

        Ok(())
    }

    #[rstest]
    #[case::first(&["--repo", "app", "ide", "zed"][..], Some("app"), &["ide", "zed"][..])]
    #[case::last(&["ide", "zed", "--repo", "app"][..], Some("app"), &["ide", "zed"][..])]
    #[case::middle(&["ide", "--repo", "app", "zed"][..], Some("app"), &["ide", "zed"][..])]
    #[case::absent(&["ide", "zed"][..], None, &["ide", "zed"][..])]
    #[case::after_the_cut(&["ide", "--", "--repo"][..], None, &["ide", "--", "--repo"][..])]
    #[case::no_name(&["ide", "zed", "--repo"][..], None, &["ide", "zed", "--repo"][..])]
    fn repo_is_taken_from_anywhere_before_the_cut(
        #[case] words: &[&str],
        #[case] repo: Option<&str>,
        #[case] rest: &[&str],
    ) {
        assert_eq!(split_repo(words), (repo, rest.to_vec()));
    }

    #[rstest]
    #[case(&[][..], "usage: overbridge config check|show|get|set [path]")]
    #[case(&["set", "only"][..], "usage: overbridge config set [--repo name] <key> [--] <value>")]
    fn a_bad_call_is_the_usage(#[case] words: &[&str], #[case] message: &str) -> Fallible {
        let root = Root::new(None)?;

        assert_eq!(run_words(&root, words), Outcome::Failed(message.to_owned()));

        Ok(())
    }
}
