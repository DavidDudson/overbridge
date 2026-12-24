//! What a workspace's agent starts with: the env and arguments layered from the root config, the workspace and the command line
//! (`src/agent-launch.ts`). Expectations in the tests are values recorded from the TypeScript functions.

use std::collections::BTreeMap;

use ob_config::EFFORTS;
use ob_proto::gui::{AgentSettings, Setting, SettingSource};
use ob_proto::state::AgentLaunch;

/// Claude Code's Code Mode switch: `1` gives the agent only REPL and Poll, `0` its normal tools.
pub const CODE_MODE_ENV: &str = "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE";

/// Starts Claude Code with Claude in Chrome.
pub const CHROME_ARG: &str = "--chrome";

/// As a model name, clears the workspace's model, so the agent starts on the root config's or its own default.
pub const DEFAULT_MODEL: &str = "default";

/// overbridge sets these itself; a launch setting may not, or the agent could bind to another workspace.
const RESERVED_ENV_PREFIX: &str = "OVERBRIDGE_";

/// The agent flag that picks its model; Claude Code takes it.
const MODEL_ARG: &str = "--model";

/// The agent flag that sets its effort level.
const EFFORT_ARG: &str = "--effort";

/// A launch with this env and these arguments.
#[must_use]
pub fn launch_of(env: BTreeMap<String, String>, args: Vec<String>) -> AgentLaunch {
    AgentLaunch {
        env,
        args,
        extra: serde_json::Map::new(),
    }
}

/// Why `name` cannot be a launch env variable, or none when it can.
#[must_use]
pub fn env_name_fault(name: &str) -> Option<String> {
    let mut chars = name.chars();
    let fits = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|found| found.is_ascii_alphanumeric() || found == '_');

    if !fits {
        return Some(
            "expected a name made of letters, digits and _, not starting with a digit".to_owned(),
        );
    }

    name.starts_with(RESERVED_ENV_PREFIX)
        .then(|| format!("{RESERVED_ENV_PREFIX}* variables are set by overbridge"))
}

/// Why a stored `launch` is not an env mapping and a list of arguments, or none when it is (`launchFault`).
#[must_use]
pub fn launch_fault(launch: &serde_json::Value) -> Option<String> {
    let Some(fields) = launch.as_object() else {
        return Some("expected a mapping with env and args".to_owned());
    };
    let env_fits = fields
        .get("env")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|env| {
            env.iter()
                .all(|(name, value)| env_name_fault(name).is_none() && value.is_string())
        });

    if !env_fits {
        return Some("env must map names to strings".to_owned());
    }
    let args_fit = fields
        .get("args")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|args| args.iter().all(serde_json::Value::is_string));

    (!args_fit).then(|| "args must be a list of strings".to_owned())
}

/// Later layers win for env; args append in layer order.
#[must_use]
pub fn merge_launch(layers: &[Option<&AgentLaunch>]) -> AgentLaunch {
    let mut env = BTreeMap::new();
    let mut args = Vec::new();

    for layer in layers.iter().flatten() {
        env.extend(layer.env.clone());
        args.extend(layer.args.iter().cloned());
    }

    launch_of(env, args)
}

/// Whether the launch sets nothing.
#[must_use]
pub fn is_empty_launch(launch: &AgentLaunch) -> bool {
    launch.env.is_empty() && launch.args.is_empty()
}

/// A malformed `--env` pair, worded as the command prints it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvFault {
    pair: String,
    why: String,
}

impl std::fmt::Display for EnvFault {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "--env '{}': {}", self.pair, self.why)
    }
}

impl std::error::Error for EnvFault {}

/// `NAME=VALUE` pairs as an env map.
///
/// # Errors
/// The first malformed pair.
pub fn parse_env_pairs(pairs: &[String]) -> Result<BTreeMap<String, String>, EnvFault> {
    pairs
        .iter()
        .map(|pair| {
            let (name, value) = pair.split_once('=').unzip();
            let fault = name.map_or_else(|| Some("expected NAME=VALUE".to_owned()), env_name_fault);

            fault.map_or_else(
                || {
                    Ok((
                        name.unwrap_or_default().to_owned(),
                        value.unwrap_or_default().to_owned(),
                    ))
                },
                |why| {
                    Err(EnvFault {
                        pair: pair.clone(),
                        why,
                    })
                },
            )
        })
        .collect()
}

/// What `relaunch`'s shorthand flags and `--env`/`-- args` add up to.
#[derive(Clone, Debug, Default)]
pub struct LaunchFlags {
    pub no_code_mode: bool,
    pub chrome: bool,
    pub env: Vec<String>,
    pub args: Vec<String>,
}

/// The launch the flags ask for.
///
/// # Errors
/// A malformed `--env` pair.
pub fn launch_from_flags(flags: &LaunchFlags) -> Result<AgentLaunch, EnvFault> {
    let mut env = BTreeMap::new();

    if flags.no_code_mode {
        env.insert(CODE_MODE_ENV.to_owned(), "0".to_owned());
    }
    env.extend(parse_env_pairs(&flags.env)?);
    let mut args = Vec::new();

    if flags.chrome {
        args.push(CHROME_ARG.to_owned());
    }
    args.extend(flags.args.iter().cloned());

    Ok(launch_of(env, args))
}

/// Env that turns Code Mode on for a Claude agent, unless the launching shell already sets it.
#[must_use]
pub fn code_mode_default(inherited: Option<&str>) -> (String, String) {
    (
        CODE_MODE_ENV.to_owned(),
        inherited
            .filter(|text| !text.is_empty())
            .unwrap_or("1")
            .to_owned(),
    )
}

/// Whether the launch uses a setting only Claude Code understands.
#[must_use]
pub fn uses_claude_only(launch: &AgentLaunch) -> bool {
    launch.env.contains_key(CODE_MODE_ENV) || launch.args.iter().any(|arg| arg == CHROME_ARG)
}

/// Whether the launch holds only what `--no-code-mode` and `--chrome` set: all an agent may choose for itself.
#[must_use]
pub fn only_shorthands(launch: &AgentLaunch) -> bool {
    launch
        .env
        .iter()
        .all(|(key, value)| key == CODE_MODE_ENV && value == "0")
        && launch.args.iter().all(|arg| arg == CHROME_ARG)
}

/// Why `name` cannot be a model name, or none when it can; a leading `-` would read as another agent flag.
#[must_use]
pub fn model_fault(name: &str) -> Option<String> {
    let mut chars = name.chars();
    let fits = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|found| {
            found.is_ascii_alphanumeric()
                || matches!(found, '.' | '_' | ':' | '/' | '[' | ']' | '-')
        });

    (!fits).then(|| {
        "expected a model name or alias such as opus or claude-opus-5-6: letters, digits and . _ : / [ ] -, starting with a letter or digit"
            .to_owned()
    })
}

/// What the installed agent said to a model probe, or why it could not run.
pub type ProbeRun = Result<(bool, String), String>;

/// How one model id fared against the installed agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelVerdict {
    Accepted,
    Unrecognized,
    Unknown(String),
}

const UNRECOGNIZED_MODEL: &str = "unrecognized_model";

/// Each distinct id in `ids`, in order, with what `probe` says of it: `unrecognized_model` in its output rejects it; a failed run
/// without that marker, or one that could not run, leaves it unknown.
pub fn probe_models(
    ids: &[String],
    mut probe: impl FnMut(&str) -> ProbeRun,
) -> Vec<(String, ModelVerdict)> {
    let mut seen: Vec<&String> = Vec::new();

    ids.iter()
        .filter(|id| {
            let fresh = !seen.contains(id);

            seen.push(id);
            fresh
        })
        .map(|id| {
            let verdict = match probe(id) {
                Ok((true, _)) => ModelVerdict::Accepted,
                Ok((false, text)) if text.contains(UNRECOGNIZED_MODEL) => {
                    ModelVerdict::Unrecognized
                }
                Ok((false, text)) => ModelVerdict::Unknown(
                    text.lines()
                        .find(|line| !line.trim().is_empty())
                        .unwrap_or("the agent failed")
                        .to_owned(),
                ),
                Err(why) => ModelVerdict::Unknown(why),
            };

            (id.clone(), verdict)
        })
        .collect()
}

/// The arguments split at the first `--`: the agent's flags, and the separator with what follows it (prompt text, never a flag).
fn split_flags(args: &[String]) -> (&[String], &[String]) {
    let cut = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());

    args.split_at(cut)
}

/// The model the launch sets, if any; the last setting wins.
#[must_use]
pub fn launch_model(launch: &AgentLaunch) -> Option<String> {
    flag_value(launch, MODEL_ARG)
}

/// The effort level the launch sets, if any; the last setting wins.
#[must_use]
pub fn launch_effort(launch: &AgentLaunch) -> Option<String> {
    flag_value(launch, EFFORT_ARG)
}

/// The launch with its model set to `model`, or with no model when `model` is none; every other setting stays, and the model
/// goes before any `--`.
#[must_use]
pub fn with_model(launch: &AgentLaunch, model: Option<&str>) -> AgentLaunch {
    with_flag(launch, MODEL_ARG, model)
}

/// [`with_model`] for the effort level.
#[must_use]
pub fn with_effort(launch: &AgentLaunch, effort: Option<&str>) -> AgentLaunch {
    with_flag(launch, EFFORT_ARG, effort)
}

/// The value of `arg` among the flags, as `arg value` or `arg=value`; the last one wins.
fn flag_value(launch: &AgentLaunch, arg: &str) -> Option<String> {
    let (flags, _prompt) = split_flags(&launch.args);

    flags
        .iter()
        .enumerate()
        .filter_map(|(at, found)| {
            if found == arg {
                flags.get(at.saturating_add(1)).cloned()
            } else {
                found
                    .strip_prefix(arg)?
                    .strip_prefix('=')
                    .map(str::to_owned)
            }
        })
        .next_back()
}

/// The launch with `arg` set to `value`, or without it when `value` is none, before any `--`.
fn with_flag(launch: &AgentLaunch, arg: &str, value: Option<&str>) -> AgentLaunch {
    let without = without_flag(&launch.args, arg);
    let (flags, tail) = split_flags(&without);
    let mut args = flags.to_vec();

    if let Some(found) = value {
        args.extend([arg.to_owned(), found.to_owned()]);
    }
    args.extend(tail.iter().cloned());

    launch_of(launch.env.clone(), args)
}

/// Which `agent-roles` entry a workspace's agent starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LaunchRole {
    #[default]
    Implementer,
    /// Started to handle a finished check.
    CheckWake,
}

impl LaunchRole {
    /// The `overbridge claude` words that ask for this role; none for the default.
    #[must_use]
    pub const fn words(self) -> &'static [&'static str] {
        match self {
            Self::Implementer => &[],
            Self::CheckWake => &["--role", "check-wake"],
        }
    }
}

/// The launch a role's `model` and `effort` make; empty when it sets neither.
#[must_use]
pub fn role_launch(model: Option<&str>, effort: Option<&str>) -> AgentLaunch {
    let args = model
        .map(|name| [MODEL_ARG, name])
        .into_iter()
        .chain(effort.map(|level| [EFFORT_ARG, level]))
        .flatten()
        .map(str::to_owned)
        .collect();

    launch_of(BTreeMap::new(), args)
}

/// The model and effort a workspace's agent starts on and which layer set each: the workspace's own launch, else the
/// root's `agent-launch`, else the implementer role.
#[must_use]
pub fn resolve_settings(
    ws: &AgentLaunch,
    root: Option<&AgentLaunch>,
    role: Option<&AgentLaunch>,
) -> AgentSettings {
    let layers = [
        (Some(ws), SettingSource::Workspace),
        (root, SettingSource::Config),
        (role, SettingSource::Role),
    ];
    let setting = |arg: &str| {
        layers
            .iter()
            .find_map(|(launch, source)| {
                flag_value((*launch)?, arg).map(|value| Setting {
                    value: Some(value),
                    source: source.clone(),
                })
            })
            .unwrap_or(Setting {
                value: None,
                source: SettingSource::Default,
            })
    };

    AgentSettings {
        model: setting(MODEL_ARG),
        effort: setting(EFFORT_ARG),
        pending: false,
    }
}

/// Whether the flags (before any `--`) set `arg`, as `arg value` or `arg=value`.
fn sets_flag(flags: &[String], arg: &str) -> bool {
    flags.iter().any(|found| {
        found == arg
            || found
                .strip_prefix(arg)
                .is_some_and(|rest| rest.starts_with('='))
    })
}

/// `args` without the flag `arg` and its value; the arguments after a `--` stay.
fn without_flag(args: &[String], arg: &str) -> Vec<String> {
    let (flags, tail) = split_flags(args);
    let mut kept = Vec::new();
    let mut skip = false;

    for found in flags {
        if skip {
            skip = false;
        } else if found == arg {
            skip = true;
        } else if !found
            .strip_prefix(arg)
            .is_some_and(|rest| rest.starts_with('='))
        {
            kept.push(found.clone());
        }
    }
    kept.extend(tail.iter().cloned());

    kept
}

/// `role` under `over`: a model or effort that `over` sets replaces the role's, so the agent never gets two. Roles apply at launch only; a running session keeps its settings until it is relaunched.
#[must_use]
pub fn layer_role(role: &AgentLaunch, over: &AgentLaunch) -> AgentLaunch {
    let (flags, _prompt) = split_flags(&over.args);
    let mut args = role.args.clone();

    for arg in [MODEL_ARG, EFFORT_ARG] {
        if sets_flag(flags, arg) {
            args = without_flag(&args, arg);
        }
    }

    merge_launch(&[Some(&launch_of(role.env.clone(), args)), Some(over)])
}

/// Whether `next` is exactly what `overbridge model` builds from `current`: the same settings, with a valid model or none and a
/// known effort level or none.
#[must_use]
pub fn only_model_changed(next: &AgentLaunch, current: &AgentLaunch) -> bool {
    let (model, effort) = (launch_model(next), launch_effort(next));
    let built = with_effort(&with_model(current, model.as_deref()), effort.as_deref());
    let again = with_effort(&with_model(next, model.as_deref()), effort.as_deref());

    model
        .as_deref()
        .is_none_or(|name| model_fault(name).is_none())
        && effort.as_deref().is_none_or(|level| {
            launch_effort(current).as_deref() == Some(level) || effort_fault(level).is_none()
        })
        && again.env == built.env
        && again.args == built.args
}

/// Why `level` is not an effort level, or none when it is.
#[must_use]
pub fn effort_fault(level: &str) -> Option<String> {
    (!EFFORTS.contains(&level)).then(|| format!("expected one of {}", EFFORTS.join(", ")))
}

/// The root config's launch layer under the workspace's own; a workspace model or effort replaces the root's, so the agent never
/// gets two.
#[must_use]
pub fn layer_launch(root: Option<&AgentLaunch>, ws: Option<&AgentLaunch>) -> AgentLaunch {
    let cleared = root.zip(ws).map(|(base, own)| {
        let mut base = base.clone();

        if launch_model(own).is_some() {
            base = with_model(&base, None);
        }
        if launch_effort(own).is_some() {
            base = with_effort(&base, None);
        }

        base
    });

    merge_launch(&[cleared.as_ref().or(root), ws])
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[rstest]
    #[case::workspace_wins(&["--model", "w"], &["--model", "c"], &["--model", "r"], Some("w"), SettingSource::Workspace)]
    #[case::then_config(&[], &["--model=c"], &["--model", "r"], Some("c"), SettingSource::Config)]
    #[case::then_role(&[], &[], &["--model", "r"], Some("r"), SettingSource::Role)]
    #[case::else_default(&[], &["--", "--model", "p"], &[], None, SettingSource::Default)]
    fn a_setting_comes_from_the_strongest_layer_that_sets_it(
        #[case] ws: &[&str],
        #[case] root: &[&str],
        #[case] role: &[&str],
        #[case] value: Option<&str>,
        #[case] source: SettingSource,
    ) {
        let launch = |args: &[&str]| launch_of(BTreeMap::new(), strings(args));
        let got = resolve_settings(&launch(ws), Some(&launch(root)), Some(&launch(role)));

        assert_eq!(
            got.model,
            Setting {
                value: value.map(str::to_owned),
                source
            }
        );
    }

    #[test]
    fn probe_models_ignores_the_marker_on_success() {
        let got = probe_models(&strings(&["a"]), |_| {
            Ok((true, "unrecognized_model".to_owned()))
        });

        assert_eq!(got, vec![("a".to_owned(), ModelVerdict::Accepted)]);
    }

    #[test]
    fn probe_models_reads_each_id_once() {
        let ids = strings(&["a", "b", "a", "c", "d"]);
        let got = probe_models(&ids, |id| match id {
            "a" => Ok((true, "hi".to_owned())),
            "b" => Ok((false, "[claude-code:unrecognized_model] x".to_owned())),
            "c" => Ok((false, "401\nlogin".to_owned())),
            _ => Err("claude timed out after 10s".to_owned()),
        });

        assert_eq!(
            got,
            vec![
                ("a".to_owned(), ModelVerdict::Accepted),
                ("b".to_owned(), ModelVerdict::Unrecognized),
                ("c".to_owned(), ModelVerdict::Unknown("401".to_owned())),
                (
                    "d".to_owned(),
                    ModelVerdict::Unknown("claude timed out after 10s".to_owned())
                ),
            ]
        );
    }

    fn launch(env: &[(&str, &str)], args: &[&str]) -> AgentLaunch {
        launch_of(
            env.iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            strings(args),
        )
    }

    #[rstest]
    #[case::none(&[], None)]
    #[case::pair(&["--model", "opus"], Some("opus"))]
    #[case::equals(&["--model=sonnet", "x"], Some("sonnet"))]
    #[case::last_wins(&["--model", "a", "--model", "b"], Some("b"))]
    #[case::after_the_separator_is_prompt(&["--chrome", "--", "--model", "z"], None)]
    #[case::dangling(&["--model"], None)]
    #[case::before_the_separator(&["--model=a", "--", "p"], Some("a"))]
    fn the_model_is_the_last_one_before_the_separator(
        #[case] args: &[&str],
        #[case] want: Option<&str>,
    ) {
        assert_eq!(launch_model(&launch(&[], args)), want.map(str::to_owned));
    }

    #[rstest]
    #[case::replaced(&["--chrome", "--model", "a", "--", "hi"], Some("b"), &["--chrome", "--model", "b", "--", "hi"])]
    #[case::cleared(&["--model=a", "--chrome"], None, &["--chrome"])]
    #[case::its_value_goes_too(&["--model", "a", "b"], Some("c"), &["b", "--model", "c"])]
    #[case::added(&[], Some("m"), &["--model", "m"])]
    #[case::before_the_separator(&["--", "x"], Some("m"), &["--model", "m", "--", "x"])]
    fn the_model_is_set_before_the_separator(
        #[case] args: &[&str],
        #[case] model: Option<&str>,
        #[case] want: &[&str],
    ) {
        assert_eq!(
            with_model(&launch(&[("K", "v")], args), model),
            launch(&[("K", "v")], want)
        );
    }

    #[rstest]
    #[case::workspace_model_replaces(launch(&[("A", "1")], &["--model", "r", "--chrome"]), Some(launch(&[("B", "2")], &["--model", "w"])), launch(&[("A", "1"), ("B", "2")], &["--chrome", "--model", "w"]))]
    #[case::root_model_kept(launch(&[], &["--model", "r"]), Some(launch(&[], &["--x"])), launch(&[], &["--model", "r", "--x"]))]
    #[case::workspace_alone(launch(&[], &[]), None, launch(&[], &[]))]
    fn the_root_layer_sits_under_the_workspaces(
        #[case] root: AgentLaunch,
        #[case] own: Option<AgentLaunch>,
        #[case] want: AgentLaunch,
    ) {
        assert_eq!(layer_launch(Some(&root), own.as_ref()), want);
    }

    #[rstest]
    #[case::set(&["--effort", "low"], Some("max"), &["--effort", "max"])]
    #[case::cleared_in_either_form(&["--effort=low", "--model", "m"], None, &["--model", "m"])]
    fn with_effort_replaces_only_the_effort(
        #[case] args: &[&str],
        #[case] effort: Option<&str>,
        #[case] want: &[&str],
    ) {
        assert_eq!(with_effort(&launch(&[], args), effort), launch(&[], want));
    }

    #[rstest]
    #[case::effort(&["--effort", "high"], true)]
    #[case::both(&["--model", "m", "--effort", "low"], true)]
    #[case::unknown_level(&["--effort", "extreme"], false)]
    #[case::another_flag(&["--effort", "low", "--x"], false)]
    fn an_agent_may_change_model_and_effort_only(#[case] next: &[&str], #[case] want: bool) {
        assert_eq!(
            only_model_changed(&launch(&[], next), &launch(&[], &[])),
            want
        );
    }

    #[test]
    fn a_workspace_effort_replaces_the_root_one() {
        let root = launch(&[], &["--effort", "low", "--model", "r"]);
        let own = launch(&[], &["--effort", "max"]);

        assert_eq!(
            layer_launch(Some(&root), Some(&own)),
            launch(&[], &["--model", "r", "--effort", "max"])
        );
    }

    #[rstest]
    #[case::both(Some("opus"), Some("high"), &["--model", "opus", "--effort", "high"])]
    #[case::effort_only(None, Some("low"), &["--effort", "low"])]
    #[case::neither(None, None, &[])]
    fn a_role_becomes_model_and_effort_flags(
        #[case] model: Option<&str>,
        #[case] effort: Option<&str>,
        #[case] want: &[&str],
    ) {
        assert_eq!(role_launch(model, effort), launch(&[], want));
    }

    #[rstest]
    #[case::role_alone(&["--model", "r", "--effort", "low"], &["--chrome"], &["--model", "r", "--effort", "low", "--chrome"])]
    #[case::model_replaced(&["--model", "r", "--effort", "low"], &["--model=w"], &["--effort", "low", "--model=w"])]
    #[case::effort_replaced(&["--model", "r", "--effort", "low"], &["--effort", "max"], &["--model", "r", "--effort", "max"])]
    #[case::prompt_flags_ignored(&["--model", "r"], &["--", "--model", "p"], &["--model", "r", "--", "--model", "p"])]
    fn a_launch_setting_replaces_the_roles(
        #[case] role: &[&str],
        #[case] over: &[&str],
        #[case] want: &[&str],
    ) {
        assert_eq!(
            layer_role(&launch(&[], role), &launch(&[("A", "1")], over)),
            launch(&[("A", "1")], want)
        );
    }

    #[test]
    fn a_missing_root_or_workspace_layer_is_the_other() {
        assert_eq!(
            layer_launch(None, Some(&launch(&[], &["--y"]))),
            launch(&[], &["--y"])
        );
        assert_eq!(
            layer_launch(Some(&launch(&[("A", "1")], &["--z"])), None),
            launch(&[("A", "1")], &["--z"])
        );
    }

    #[rstest]
    #[case::ok(&["A=1", "B=x=y"], Ok(&[("A", "1"), ("B", "x=y")][..]))]
    #[case::no_equals(&["A"], Err("--env 'A': expected NAME=VALUE"))]
    #[case::digit_first(&["1A=x"], Err("--env '1A=x': expected a name made of letters, digits and _, not starting with a digit"))]
    #[case::reserved(&["OVERBRIDGE_X=1"], Err("--env 'OVERBRIDGE_X=1': OVERBRIDGE_* variables are set by overbridge"))]
    #[case::empty_name(&["=v"], Err("--env '=v': expected a name made of letters, digits and _, not starting with a digit"))]
    #[case::empty_value(&["A="], Ok(&[("A", "")][..]))]
    fn env_pairs_are_parsed_or_the_first_bad_one_named(
        #[case] pairs: &[&str],
        #[case] want: Result<&[(&str, &str)], &str>,
    ) {
        let got = parse_env_pairs(&strings(pairs)).map_err(|fault| fault.to_string());
        let want = want
            .map(|list| {
                list.iter()
                    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                    .collect::<BTreeMap<_, _>>()
            })
            .map_err(str::to_owned);

        assert_eq!(got, want);
    }

    #[rstest]
    #[case::renames_only_the_model(launch(&[], &["--model", "n"]), launch(&[], &[]), true)]
    #[case::bad_model(launch(&[], &["--model", "-bad"]), launch(&[], &[]), false)]
    #[case::other_flag_changed(launch(&[], &["--model", "n", "--x"]), launch(&[], &[]), false)]
    #[case::model_removed(launch(&[], &[]), launch(&[], &["--model", "o"]), true)]
    #[case::unlisted_effort_kept(launch(&[], &["--effort", "x", "--model", "n"]), launch(&[], &["--effort", "x"]), true)]
    #[case::env_kept(launch(&[("K", "1")], &["--model", "n"]), launch(&[("K", "1")], &[]), true)]
    fn only_the_model_may_differ(
        #[case] next: AgentLaunch,
        #[case] current: AgentLaunch,
        #[case] want: bool,
    ) {
        assert_eq!(only_model_changed(&next, &current), want);
    }

    #[rstest]
    #[case("opus", true)]
    #[case("claude-opus-5-6", true)]
    #[case("a[1m]", true)]
    #[case("x:y/z", true)]
    #[case("-x", false)]
    #[case("", false)]
    #[case("a b", false)]
    fn model_names(#[case] name: &str, #[case] ok: bool) {
        assert_eq!(model_fault(name).is_none(), ok);
    }

    #[test]
    fn shorthands_and_code_mode() {
        let off = launch(&[(CODE_MODE_ENV, "0")], &["--chrome"]);

        assert_eq!(
            (only_shorthands(&off), uses_claude_only(&off)),
            (true, true)
        );
        assert_eq!(
            (
                only_shorthands(&launch(&[], &["--chrome", "x"])),
                uses_claude_only(&launch(&[], &["--chrome", "x"]))
            ),
            (false, true)
        );
        assert_eq!(
            only_shorthands(&launch(&[(CODE_MODE_ENV, "1")], &[])),
            false
        );
        assert_eq!(code_mode_default(None).1, "1");
        assert_eq!(code_mode_default(Some("0")).1, "0");
        assert_eq!(code_mode_default(Some("")).1, "1");

        let flags = LaunchFlags {
            no_code_mode: true,
            chrome: true,
            env: strings(&["A=1"]),
            args: strings(&["--q"]),
        };

        assert_eq!(
            launch_from_flags(&flags).map_err(|fault| fault.to_string()),
            Ok(launch(
                &[(CODE_MODE_ENV, "0"), ("A", "1")],
                &["--chrome", "--q"]
            ))
        );
        assert_eq!(env_name_fault("a_b9"), None);
        assert!(is_empty_launch(&launch(&[], &[])));
    }

    #[rstest]
    #[case::not_a_mapping(serde_json::json!("x"), Some("expected a mapping with env and args"))]
    #[case::env_value(serde_json::json!({"env": {"A": 1}, "args": []}), Some("env must map names to strings"))]
    #[case::reserved_name(serde_json::json!({"env": {"OVERBRIDGE_X": "1"}, "args": []}), Some("env must map names to strings"))]
    #[case::args_item(serde_json::json!({"env": {}, "args": [1]}), Some("args must be a list of strings"))]
    #[case::fine(serde_json::json!({"env": {"A": "1"}, "args": ["--q"]}), None)]
    fn a_stored_launch_is_checked_for_its_shape(
        #[case] stored: serde_json::Value,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(launch_fault(&stored).as_deref(), want);
    }
}
