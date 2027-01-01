//! The agent a started workspace runs, and the check that its tab could load the overbridge skills.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use ob_spawn::capture;
use ob_work::{ItemFacts, ItemNames};
use ob_ws::{KnownMarketplace, PluginProblems};
use serde_json::Value;

use crate::Ctx;
use crate::add::package_dir;
use crate::failure::Failure;
use crate::new::non_empty;
use crate::opening::log;
use crate::state::{agent_of, read_state_value, record_in};

/// How long `claude plugin marketplace list` may run.
const PROBE_LIMIT: Duration = Duration::from_mins(15);

/// The work item a new workspace is for, which `agent-rules` match against.
pub(crate) struct ItemRef<'item> {
    pub(crate) names: &'item ItemNames<'item>,
    pub(crate) id: &'item str,
}

/// One root `agent-rules` entry: each list that is set must match one of its values, ignoring case; an empty list matches every item.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    pub(crate) agent: String,
    pub(crate) priority: Vec<String>,
    pub(crate) labels: Vec<String>,
    pub(crate) parent: Vec<String>,
}

fn comparable(text: &str) -> String {
    text.trim().to_lowercase()
}

pub(crate) fn any_of(wanted: &[String], have: &[String]) -> bool {
    let held: Vec<String> = have.iter().map(|text| comparable(text)).collect();

    wanted.is_empty() || wanted.iter().any(|text| held.contains(&comparable(text)))
}

/// Whether the item has one of each set list: its priority, a label and an item above it.
pub(crate) fn criteria_match(
    (priority, labels, parent): (&[String], &[String], &[String]),
    facts: &ItemFacts,
) -> bool {
    let held: Vec<String> = Some(facts.priority.clone())
        .filter(|name| !name.is_empty())
        .into_iter()
        .collect();

    any_of(priority, &held) && any_of(labels, &facts.labels) && any_of(parent, &facts.ancestors)
}

/// The index of the first rule whose every set criterion matches `facts`.
pub(crate) fn matching_rule(rules: &[Rule], facts: &ItemFacts) -> Option<usize> {
    rules
        .iter()
        .position(|rule| criteria_match((&rule.priority, &rule.labels, &rule.parent), facts))
}

/// The `agent-rules` of the resolved root config.
fn rules_of(layers: &Value) -> Vec<Rule> {
    let words = |entry: &Value, key: &str| -> Vec<String> {
        entry
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|word| word.as_str().map(str::to_owned))
            .collect()
    };

    layers
        .get("agentRules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some(Rule {
                agent: entry.get("agent")?.as_str()?.to_owned(),
                priority: words(entry, "priority"),
                labels: words(entry, "labels"),
                parent: words(entry, "parent"),
            })
        })
        .collect()
}

/// `name`'s agent and whether the workspace exists (it keeps its agent): its own, else `explicit`, else the
/// first matching `agent-rules`, else the root default.
///
/// `item` is read only when a rule could apply.
fn choose_agent(
    ctx: &mut Ctx<'_>,
    name: &str,
    explicit: Option<&str>,
    item: Option<&ItemRef<'_>>,
) -> Result<(String, bool), Failure> {
    let state = read_state_value(ctx)?;
    let existing = state.as_ref().and_then(|root| record_in(root, name));

    if let Some(record) = existing {
        return Ok((agent_of(record)?, true));
    }
    let agent = match explicit {
        Some(kind) => kind.to_owned(),
        None => ruled_agent(ctx, name, item)?,
    };

    Ok((agent, false))
}

/// The first `agent-rules` entry's agent that matches `item`, else the root default.
fn ruled_agent(
    ctx: &mut Ctx<'_>,
    name: &str,
    item: Option<&ItemRef<'_>>,
) -> Result<String, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"), ctx.env.vocabulary)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let json = layers.to_json();
    let default = json
        .get("agent")
        .and_then(Value::as_str)
        .unwrap_or("claude")
        .to_owned();
    let rules = rules_of(json);
    let Some(found) = item.filter(|_item| !rules.is_empty()) else {
        return Ok(default);
    };
    let facts = found.names.facts(found.id).map_err(Failure::say)?;
    let Some(facts) = facts else {
        log(
            ctx,
            &format!(
                "agent-rules: cannot read {} from {}. {name} runs the default agent, {default}",
                found.id,
                found.names.tracker()
            ),
        );

        return Ok(default);
    };
    let Some(index) = matching_rule(&rules, &facts) else {
        return Ok(default);
    };
    let agent = rules
        .get(index)
        .map_or_else(String::new, |rule| rule.agent.clone());

    log(
        ctx,
        &format!(
            "agent-rules[{index}] matches {}: {name} runs {agent}",
            found.id
        ),
    );

    Ok(agent)
}

/// The agent workspace `name` runs.
pub(crate) fn agent_for(
    ctx: &mut Ctx<'_>,
    name: &str,
    explicit: Option<&str>,
) -> Result<String, Failure> {
    choose_agent(ctx, name, explicit, None).map(|(agent, _existing)| agent)
}

/// The agent to create workspace `name` with, after checking it can load the skills; none for an existing workspace unless `explicit`.
pub(crate) fn new_agent(
    ctx: &mut Ctx<'_>,
    name: &str,
    explicit: Option<&str>,
    item: &ItemRef<'_>,
) -> Result<Option<String>, Failure> {
    let (agent, existing) = choose_agent(ctx, name, explicit, Some(item))?;

    require_plugins(ctx, &agent)?;

    Ok(if existing {
        explicit.map(str::to_owned)
    } else {
        Some(agent)
    })
}

/// Claude's config folder: `CLAUDE_CONFIG_DIR`, else `.claude` in the home folder.
fn claude_dir(ctx: &Ctx<'_>) -> PathBuf {
    non_empty(ctx.var, "CLAUDE_CONFIG_DIR").map_or_else(
        || PathBuf::from(non_empty(ctx.var, "HOME").unwrap_or_default()).join(".claude"),
        PathBuf::from,
    )
}

/// The marketplaces Claude knows, or none when `claude` is missing or the call fails: a probe never blocks a start.
fn known_marketplaces(ctx: &Ctx<'_>) -> Vec<KnownMarketplace> {
    let mut claude = Command::new("claude");

    claude.args(["plugin", "marketplace", "list", "--json"]);

    if let Some(path) = (ctx.var)("PATH") {
        claude.env("PATH", path);
    }

    capture(&mut claude, PROBE_LIMIT)
        .ok()
        .filter(|done| done.success)
        .map_or_else(Vec::new, |done| {
            ob_ws::parse_known_marketplaces(&done.stdout)
        })
}

/// Warnings for bundled mods that would load but cannot; none if the root config disables them or the user
/// overrides one.
fn bundled_warnings(ctx: &Ctx<'_>, package: &Path) -> Vec<String> {
    let layers =
        ob_cli::load_root_layers(&ctx.env.root.join("config.yml"), ctx.env.vocabulary).ok();
    let json = layers.as_ref().map(ob_config::RootLayers::to_json);
    let enabled = json
        .and_then(|loaded| loaded.get("bundledMods"))
        .and_then(Value::as_bool)
        .unwrap_or(true);

    if !enabled {
        return Vec::new();
    }
    let home = PathBuf::from(non_empty(ctx.var, "HOME").unwrap_or_default());
    let claude = non_empty(ctx.var, "CLAUDE_CONFIG_DIR");
    let off = json.map_or_default(ob_ws::mods_off);
    let mods = json.map(|loaded| {
        let dir = ob_ws::mods_dir(
            loaded.get("modsDir").and_then(Value::as_str),
            &home,
            claude.as_deref(),
            &ctx.env.root,
        );

        ob_ws::mods_settings(&dir, &|_line| {})
    });
    let overridden = mods
        .as_ref()
        .map_or_else(Vec::new, ob_ws::PluginSettings::user_mod_names);

    let unloaded: Vec<&str> = overridden
        .into_iter()
        .chain(off.iter().map(String::as_str))
        .collect();

    ob_ws::bundled_mod_problems(&package.join("mods"), &unloaded)
}

/// Problems that leave the new tab's agent without the overbridge skills.
fn plugin_check(ctx: &Ctx<'_>) -> PluginProblems {
    let Some(package) = package_dir(ctx.var) else {
        return PluginProblems {
            errors: vec![
                "cannot find the overbridge package (set OVERBRIDGE_PACKAGE), so this install has no Claude plugins. Reinstall overbridge."
                    .to_owned(),
            ],
            warnings: Vec::new(),
        };
    };
    let dirs = ob_ws::skill_dirs(&claude_dir(ctx));
    let skills = ob_ws::required_skill_problems(&dirs);

    let known = known_marketplaces(ctx);
    let mut problems = ob_ws::plugin_problems(&package, &known, bundled_warnings(ctx, &package));

    problems.errors.extend(skills);
    problems
        .errors
        .extend(ob_ws::hollow_plugin_problems(&package, &dirs));

    problems
}

/// Stop before any workspace exists when its agent could not load the overbridge skills; print the warnings.
pub(crate) fn require_plugins(ctx: &mut Ctx<'_>, agent: &str) -> Result<(), Failure> {
    let PluginProblems { errors, warnings } = plugin_check(ctx);

    if !errors.is_empty() {
        return Err(Failure::say(format!(
            "the new tab's {agent} would lack the overbridge skills, so commands such as /loop-item would be unknown:\n{}",
            errors.join("\n")
        )));
    }

    for line in warnings {
        log(ctx, &line);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use ob_work::ItemFacts;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Rule, matching_rule};

    fn rule(agent: &str, priority: &[&str], labels: &[&str], parent: &[&str]) -> Rule {
        let words = |list: &[&str]| list.iter().map(|word| (*word).to_owned()).collect();

        Rule {
            agent: agent.to_owned(),
            priority: words(priority),
            labels: words(labels),
            parent: words(parent),
        }
    }

    fn facts(priority: &str, labels: &[&str], ancestors: &[&str]) -> ItemFacts {
        let words = |list: &[&str]| list.iter().map(|word| (*word).to_owned()).collect();

        ItemFacts {
            complete: true,
            fields: std::collections::BTreeMap::new(),
            priority: priority.to_owned(),
            labels: words(labels),
            ancestors: words(ancestors),
        }
    }

    #[rstest]
    #[case::label(vec![rule("other", &[], &["Bug"], &[])], facts("", &["bug"], &[]), Some(0))]
    #[case::first_match_wins(vec![rule("other", &[], &["x"], &[]), rule("claude", &[], &["bug"], &[])], facts("", &["bug"], &[]), Some(1))]
    #[case::every_set_list_must_match(vec![rule("other", &["Low"], &["bug"], &[])], facts("High", &["bug"], &[]), None)]
    #[case::priority_and_label(vec![rule("other", &["low"], &["bug"], &[])], facts("Low", &["bug"], &[]), Some(0))]
    #[case::no_priority_never_matches_one(vec![rule("other", &["Low"], &[], &[])], facts("", &[], &[]), None)]
    #[case::ancestor(vec![rule("other", &[], &[], &["o/r#70"])], facts("", &[], &["o/r#7", "o/r#70"]), Some(0))]
    #[case::none(vec![], facts("Low", &["bug"], &["o/r#70"]), None)]
    fn the_first_rule_whose_criteria_all_match_wins(
        #[case] rules: Vec<Rule>,
        #[case] item: ItemFacts,
        #[case] want: Option<usize>,
    ) {
        assert_eq!(matching_rule(&rules, &item), want);
    }
}
