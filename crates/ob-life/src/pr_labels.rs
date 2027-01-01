//! Root `pr-label-rules`: a PR gets the labels its work item earns, once, when `pr` first records it.
//!
//! Only an open PR of the signed-in user is labelled. A PR that could not be judged is tried again by the next `pr`.
//! Nothing here fails the command.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::path::Path;

use serde_json::{Map, Value, json};

use ob_git::{bare_path, default_branch};
use ob_guard::gh_write::pr_write;
use ob_refresh::{gh_facts, worklist_values::Values};
use ob_stacks::{containing, local_stacks, worktree_path};
use ob_work::{ItemFacts, ItemNames};

use crate::Ctx;
use crate::add::get_repo;
use crate::failure::Failure;
use crate::gh_pr::{invalidate_path, slug_of};
use crate::hosted::SessionApi as _;
use crate::pr_record::{Found, asked};
use crate::start::{GIT_LIMIT, committed_config, project_management};
use crate::start_agent::{any_of, criteria_match};
use ob_fs::{LockPolicy, SystemPace, read_json, update_json};

/// Per repo, the PR numbers already judged; outside workspace state, so it outlives a removed workspace.
const JUDGED: &str = "pr-labels.json";

#[derive(Debug, Default, PartialEq, Eq)]
struct LabelRule {
    add: Vec<String>,
    labels: Vec<String>,
    priority: Vec<String>,
    parent: Vec<String>,
    fields: Vec<(String, Vec<String>)>,
}

fn words(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|word| word.as_str().map(str::to_owned))
        .collect()
}

fn rules_of(layers: &Value) -> Vec<LabelRule> {
    layers
        .get("prLabelRules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|entry| LabelRule {
            add: words(entry.get("add")),
            labels: words(entry.get("labels")),
            priority: words(entry.get("priority")),
            parent: words(entry.get("parent")),
            fields: entry
                .get("fields")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(name, values)| (name.to_lowercase(), words(Some(values))))
                .collect(),
        })
        .collect()
}

/// Whether `have` lacks `label`, ignoring case as GitHub does.
fn lacks(have: &[String], label: &str) -> bool {
    !have.iter().any(|held| held.eq_ignore_ascii_case(label))
}

/// The labels of every rule that matches `facts`, each once, in rule order.
fn earned(rules: &[LabelRule], facts: &ItemFacts) -> Vec<String> {
    rules
        .iter()
        .filter(|rule| {
            criteria_match((&rule.priority, &rule.labels, &rule.parent), facts)
                && rule.fields.iter().all(|(name, wanted)| {
                    any_of(wanted, facts.fields.get(name).map_or(&[], Vec::as_slice))
                })
        })
        .flat_map(|rule| rule.add.iter())
        .fold(Vec::new(), |mut found, label| {
            if lacks(&found, label) {
                found.push(label.clone());
            }

            found
        })
}

/// The PRs of a claim and of the other layers of its stack, each with its branch.
fn layers(root: &Path, item: &Found) -> BTreeMap<u64, String> {
    let stacks = local_stacks(root, &item.repo).unwrap_or_default();

    containing(&stacks, &item.branch)
        .into_iter()
        .flat_map(|stack| stack.layers.iter())
        .filter_map(|layer| Some((layer.pr?, layer.branch.clone())))
        .chain([(item.pr, item.branch.clone())])
        .collect()
}

fn item_names<Out: Default>(
    ctx: &Ctx<'_>,
    repo: &str,
    read: impl FnOnce(&ItemNames<'_>) -> Result<Out, String>,
) -> Result<Out, String> {
    let why = |failure| match failure {
        Failure::Message(why) => why,
        Failure::Reported | Failure::Fallback => "the repo's config was not read".to_owned(),
    };
    let spec = get_repo(ctx, repo).map_err(why)?;
    let default =
        default_branch(&ctx.env.root, &spec, GIT_LIMIT).map_err(|fault| fault.to_string())?;
    let config = committed_config(ctx, &spec, &default).map_err(why)?;
    let Ok(block) = project_management(&config, (repo, &default)) else {
        return Ok(Out::default());
    };
    let bare = bare_path(&ctx.env.root, repo);
    let path = (ctx.var)("PATH");
    let names = ItemNames::new(block, &bare, path.as_deref(), ctx.items).map_err(String::from)?;

    read(&names)
}

/// The labels the item of `branch` earns; none for a branch that names no item.
fn earned_by(
    ctx: &Ctx<'_>,
    rules: &[LabelRule],
    (repo, branch): (&str, &str),
) -> Result<Vec<String>, String> {
    item_names(ctx, repo, |names| {
        let id = names.id_from_branch(branch).map_err(String::from)?;

        if id.is_empty() {
            return Ok(Vec::new());
        }

        names
            .facts(&id)
            .map_err(String::from)?
            .filter(|facts| facts.complete)
            .map(|facts| earned(rules, &facts))
            .ok_or_else(|| format!("cannot read {id} from {}", names.tracker()))
    })
}

fn login(ctx: &Ctx<'_>, tree: &Path) -> Option<String> {
    let values = Values::new(&ctx.env.meta());
    let now = i64::try_from(ctx.now_ms).unwrap_or(i64::MAX);

    gh_facts::login(&values, &ctx.var, now, |args| {
        asked(ctx.var, tree, args)
            .ok()
            .map(|out| out.trim().to_owned())
    })
}

/// Add what PR `pr` lacks of `labels`, when it is open and the user's own. The labels added.
fn add_labels(
    ctx: &Ctx<'_>,
    (ws, tree): (&str, &Path),
    (pr, labels): (u64, &[String]),
) -> Result<Vec<String>, String> {
    let me = login(ctx, tree).ok_or("gh says no signed-in user")?;
    let path = format!("repos/{{owner}}/{{repo}}/pulls/{pr}");
    let view = asked(
        ctx.var,
        tree,
        &[
            "api",
            &path,
            "--jq",
            "{author: .user.login, state, labels: [.labels[].name]}",
        ],
    )
    .map_err(|fault| fault.to_string())?;
    let view: Value = serde_json::from_str(&view).map_err(|bad| bad.to_string())?;

    if view.get("author").and_then(Value::as_str) != Some(me.as_str())
        || view.get("state").and_then(Value::as_str) != Some("open")
    {
        return Ok(Vec::new());
    }
    let held = words(view.get("labels"));
    let missing: Vec<String> = labels
        .iter()
        .filter(|label| lacks(&held, label))
        .cloned()
        .collect();

    if missing.is_empty() {
        return Ok(missing);
    }
    let target = format!("repos/{{owner}}/{{repo}}/issues/{pr}/labels");
    let fields: Vec<String> = missing
        .iter()
        .map(|label| format!("labels[]={label}"))
        .collect();
    let args: Vec<&str> = ["api", "-X", "POST", &target]
        .into_iter()
        .chain(fields.iter().flat_map(|field| ["-f", field.as_str()]))
        .collect();
    ob_work::private::gh(&ctx.env.root, &args, tree, None)?;
    let wrote = asked(ctx.var, tree, &args);

    // a failed write may still have changed something
    let number = pr.to_string();

    if let (Some(obd), Some(slug), Some(write)) = (
        ctx.obd,
        slug_of(tree),
        pr_write(&["pr".to_owned(), "edit".to_owned(), number]),
    ) {
        drop(obd.call("POST", &invalidate_path(&slug, Some(ws), &write), None));
    }
    wrote.map_err(|fault| fault.to_string())?;

    Ok(missing)
}

/// The PR numbers of `repo` already judged, read from the `JUDGED` file.
fn judged(all: &Map<String, Value>, repo: &str) -> BTreeSet<u64> {
    all.get(repo)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .collect()
}

/// Label PR `pr` of `branch` and say what was added. Whether it is judged, so no later `pr` tries again.
fn judge(
    ctx: &mut Ctx<'_>,
    rules: &[LabelRule],
    (ws, tree): (&str, &Path),
    (repo, branch, pr): (&str, &str, u64),
) -> bool {
    let outcome = earned_by(ctx, rules, (repo, branch)).and_then(|labels| {
        if labels.is_empty() {
            Ok(labels)
        } else {
            add_labels(ctx, (ws, tree), (pr, &labels))
        }
    });

    let line = match &outcome {
        Ok(added) if added.is_empty() => return true,
        Ok(added) => format!("PR #{pr}: pr-label-rules added {}", added.join(", ")),
        Err(why) => format!("overbridge: PR #{pr} not labelled: {why}. Run `overbridge pr {repo}`"),
    };
    drop(writeln!(ctx.out, "{line}"));

    outcome.is_ok()
}

/// Label each recorded PR, and each other layer of its stack, that was not judged before.
pub(crate) fn apply(ctx: &mut Ctx<'_>, ws: &str, found: &[Found]) {
    let rules = match ob_cli::load_root_layers(&ctx.env.root.join("config.yml"), ctx.env.vocabulary)
    {
        Ok(layers) => rules_of(layers.to_json()),
        Err(fault) => {
            drop(writeln!(
                ctx.err,
                "overbridge: pr-label-rules not applied: {fault}"
            ));

            return;
        }
    };

    if rules.is_empty() {
        return;
    }
    let meta = ctx.env.meta();
    let file = meta.join(JUDGED);

    for item in found {
        let tree = worktree_path(&ctx.env.root, ws, &item.repo);
        let prs = layers(&ctx.env.root, item);
        let before = judged(
            &read_json(&file).unwrap_or_default().unwrap_or_default(),
            &item.repo,
        );
        let done: Vec<u64> = prs
            .iter()
            .filter(|(pr, _branch)| !before.contains(pr))
            .filter_map(|(&pr, branch)| {
                judge(ctx, &rules, (ws, &tree), (&item.repo, branch, pr)).then_some(pr)
            })
            .collect();

        if done.is_empty() {
            continue;
        }
        let kept = update_json(
            &file,
            (&meta.join("pr-labels.lock"), LockPolicy::default()),
            &SystemPace,
            Map::new,
            |all: &mut Map<String, Value>| {
                let numbers: BTreeSet<u64> = judged(all, &item.repo)
                    .into_iter()
                    .chain(done.iter().copied())
                    .collect();
                all.insert(item.repo.clone(), json!(numbers));

                Ok::<(), Infallible>(())
            },
        );

        if kept.is_err() {
            drop(writeln!(
                ctx.err,
                "overbridge: the labelled PRs of {} were not recorded",
                item.repo
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn facts() -> ItemFacts {
        ItemFacts {
            priority: "Low".to_owned(),
            labels: vec!["bug".to_owned()],
            ancestors: vec!["ENG-1".to_owned()],
            fields: BTreeMap::from([("team".to_owned(), vec!["Payments".to_owned()])]),
            complete: true,
        }
    }

    #[rstest]
    #[case::field(r#"[{"add":["pay"],"fields":{"Team":["payments"]}}]"#, &["pay"])]
    #[case::other_value(r#"[{"add":["pay"],"fields":{"Team":["search"]}}]"#, &[])]
    #[case::missing_field(r#"[{"add":["pay"],"fields":{"Squad":["payments"]}}]"#, &[])]
    #[case::every_criterion(r#"[{"add":["a"],"priority":["low"],"parent":["ENG-2"]}]"#, &[])]
    #[case::all_matching_rules_once(
        r#"[{"add":["a","b"],"priority":["low"]},{"add":["B","c"],"parent":["eng-1"]}]"#,
        &["a", "b", "c"]
    )]
    fn matching_rules_earn_their_labels(#[case] rules: &str, #[case] want: &[&str]) {
        let layers = json!({ "prLabelRules": serde_json::from_str::<Value>(rules).unwrap() });

        assert_eq!(earned(&rules_of(&layers), &facts()), want);
    }
}
