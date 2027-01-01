//! `overbridge start <repo> --stack <id1> <id2>... [--name slug]`: ids in dependency order, bottom first.
//!
//! One workspace (`--name`, else the bottom item's name plus `-stack`) holds `repo` with a `gh stack` of one
//! layer per item, each on its item's branch. The claim sits on the bottom branch and HEAD stays there;
//! `claim_owner` sees the other layers through gh-stack's catalog, so no other workspace can take them. The
//! agent runs `/loop-item` for the bottom item and is told the layers above are queued.

use std::path::Path;

use ob_git::{bare_path, default_branch};
use ob_stacks::{cover, local_stacks, worktree_path};
use ob_work::{ItemNames, NameFault, branch_stamp};

use super::{
    GIT_LIMIT, Name, Opened, Prompts, committed_config, fetch_once, git_ok, log, open_workspace,
    project_management, require_plugins, require_session, show_tab,
};
use crate::Ctx;
use crate::add::get_repo;
use crate::checkout::{claim_owner, holder_note};
use crate::checkout_pr::Gh;
use crate::failure::Failure;
use crate::names;
use crate::new::valid_name;
use crate::start_agent::{ItemRef, agent_for, new_agent};
use crate::start_branch::Unique;
use crate::start_branch::{Probe, workspace_of};
use crate::state::{read_state_value, record_in};

/// Suffix of the workspace name derived from the bottom item.
const STACK_SUFFIX: &str = "-stack";

/// What a caller gave besides the repo and the ids.
pub(super) struct StackFlags<'flags> {
    pub(super) name: Option<&'flags str>,
    pub(super) prompt: Option<&'flags str>,
    pub(super) agent: Option<&'flags str>,
}

/// The layers of the stack a new workspace is given: every branch bottom first, and those of them that did not exist before.
#[derive(Clone, Copy)]
pub(super) struct Layers<'layers> {
    pub(super) branches: &'layers [String],
    pub(super) made: &'layers [String],
}

/// The first of `words` that an earlier one repeats.
pub(super) fn repeated<Word: PartialEq>(words: &[Word]) -> Option<&Word> {
    words
        .iter()
        .enumerate()
        .find(|(at, word)| words.get(..*at).is_some_and(|before| before.contains(word)))
        .map(|(_at, word)| word)
}

/// The first message of the stack's agent, after the bottom item's `/loop-item`.
fn brief(repo: &str, items: &[(&str, &str)]) -> String {
    let layers = items
        .iter()
        .enumerate()
        .map(|(at, (id, branch))| format!("{}. {id} ({branch})", at.saturating_add(1)))
        .collect::<Vec<_>>()
        .join("; ");

    format!(
        "This workspace holds a gh stack of {} layers, bottom first: {layers}. You start on layer 1. Move up with 'gh stack up' and run 'overbridge pr {repo}' after each move.",
        items.len()
    )
}

/// Drop a half-built local stack and the branches that were made for it; nothing was pushed.
fn undo_stack(ctx: &Ctx<'_>, tree: &Path, bare: &Path, made: &[String]) {
    git_ok(ctx, tree, &["switch", "--quiet", "--detach"]);
    drop(
        Gh {
            var: ctx.var,
            dir: tree,
        }
        .run(&["stack", "unstack", "--local"]),
    );

    for branch in made {
        git_ok(ctx, bare, &["branch", "-D", branch]);
    }
}

/// Builds the stack on the claimed bottom branch: `gh stack init` adopts it and makes the rest, leaving HEAD on the top, then HEAD returns to the
/// bottom. A failure undoes what was built.
pub(super) fn build(
    ctx: &Ctx<'_>,
    (ws, repo): (&str, &str),
    layers: &Layers<'_>,
) -> Result<(), Failure> {
    let tree = worktree_path(&ctx.env.root, ws, repo);
    let bare = bare_path(&ctx.env.root, repo);
    let [bottom, ..] = layers.branches else {
        return Err(Failure::say("a stack needs at least two items"));
    };
    let built = Gh {
        var: ctx.var,
        dir: &tree,
    }
    .stack_init(layers.branches)
    .and_then(|()| {
        if git_ok(ctx, &tree, &["switch", bottom]) {
            Ok(())
        } else {
            Err(Failure::say(format!(
                "`git -C {} switch {bottom}` failed",
                tree.display()
            )))
        }
    });

    if built.is_err() {
        undo_stack(ctx, &tree, &bare, layers.made);
    }

    built
}

/// A refused item name, said as the failure it is.
fn named(fault: NameFault) -> Failure {
    Failure::say(fault)
}

/// The branch of every item, each item resolved before anything exists, so a typo in the last id leaves nothing behind.
fn resolve_branches(
    names: &ItemNames<'_>,
    ids: &[String],
) -> Result<(Vec<String>, Vec<String>), Failure> {
    let said = Failure::say;
    let mut titles = Vec::new();
    let mut branches = Vec::new();

    for id in ids {
        let title = names
            .title(id)
            .map_err(named)?
            .ok_or_else(|| said(format!("{id}: not found in {}", names.tracker())))?;

        branches.push(names.branch_name(id, &title, None).map_err(named)?);
        titles.push(title);
    }

    if let Some(same) = repeated(&branches) {
        return Err(said(format!("two items map to branch {same}")));
    }

    Ok((titles, branches))
}

/// The workspace made for this stack, wherever its claim has moved, else the one of this name that holds the bottom item.
fn holder_of(
    ctx: &Ctx<'_>,
    state: &serde_json::Value,
    wanted: names::Wanted<'_>,
    (name, chosen): (&str, Option<&str>),
    id_of: &dyn Fn(&str) -> String,
) -> Option<String> {
    names::working_on(state, wanted, ctx.now_ms)
        .filter(|holder| chosen.is_none_or(|asked| holder == asked))
        // one still being built has no claim yet: opening it by name says what of the flags it ignores
        .filter(|holder| {
            record_in(state, holder)
                .and_then(|record| record.get("repos")?.get(wanted.repo)?.get("branch"))
                .is_some()
        })
        .or_else(|| {
            workspace_of(state, (wanted.repo, wanted.branch), ctx.now_ms, &|branch| {
                id_of(branch)
            })
            .filter(|holder| chosen.map_or_else(|| holder.starts_with(name), |asked| holder == asked))
            // a workspace made for another stack is not this one's, though it holds the bottom item
            .filter(|holder| {
                record_in(state, holder)
                    .and_then(|record| record.get("topic")?.as_str())
                    .is_none_or(|topic| topic == wanted.topic)
            })
        })
}

/// The name the stack's workspace asks for: the chosen one, else the bottom item's with a suffix.
fn stack_name(
    names: &ItemNames<'_>,
    (bottom_id, repo, title): (&str, &str, Option<&str>),
    chosen: Option<&str>,
    next_major: bool,
) -> Result<String, Failure> {
    let name = match chosen {
        Some(chosen) => chosen.to_owned(),
        None => format!(
            "{}{STACK_SUFFIX}",
            names
                .workspace_name(bottom_id, repo, title, next_major)
                .map_err(named)?
        ),
    };

    if !valid_name(&name) {
        return Err(Failure::say(format!("invalid workspace name '{name}'")));
    }

    Ok(name)
}

/// Show the workspace that already has this stack.
fn join(
    ctx: &mut Ctx<'_>,
    holder: &str,
    bottom_id: &str,
    flags: &StackFlags<'_>,
) -> Result<(), Failure> {
    let agent = agent_for(ctx, holder, flags.agent)?;

    require_plugins(ctx, &agent)?;
    require_session(ctx)?;
    log(ctx, &format!("{bottom_id} is in {holder}"));
    show_tab(ctx, holder, flags.prompt, None)?;
    drop(writeln!(ctx.out, "{holder}"));

    Ok(())
}

/// A layer whose plain branch name is left over locally gets a stamped one, or is refused under `branch.unique: never`: a stack starts new
/// branches only.
fn unused_branches(
    names: &ItemNames<'_>,
    probe: &Probe<'_>,
    (ids, plain): (&[String], &[String]),
    (mode, now_ms): (Unique, u64),
) -> Result<Vec<String>, Failure> {
    let stamp = branch_stamp(now_ms);

    ids.iter()
        .zip(plain)
        .map(|(id, branch)| {
            if !probe.exists(branch) {
                return Ok(branch.clone());
            }

            if mode == Unique::Never {
                return Err(Failure::say(format!(
                    "branch {branch} already exists. branch.unique is never, so a stack cannot use it"
                )));
            }
            let title = names.title(id).map_err(named)?.unwrap_or_default();

            let stamped = names
                .branch_name(id, &title, Some(&stamp))
                .map_err(Failure::say)?;

            if probe.exists(&stamped) {
                return Err(Failure::say(format!(
                    "branch {stamped} already exists. Try again in a minute"
                )));
            }

            Ok(stamped)
        })
        .collect()
}

/// Refuse layers that exist on origin (they belong to checking out their PR or stack) or that another workspace claims.
fn refuse_taken(
    ctx: &Ctx<'_>,
    probe: &Probe<'_>,
    state: &serde_json::Value,
    (name, repo): (&str, &str),
    branches: &[String],
) -> Result<(), Failure> {
    let said = Failure::say;

    if let Some(remote) = branches
        .iter()
        .find(|branch| probe.has_ref(&format!("refs/remotes/origin/{branch}")))
    {
        return Err(said(format!(
            "{remote} already exists on origin. Pull an existing stack with `overbridge checkout {repo} '#<pr>'`"
        )));
    }
    let stacks = local_stacks(&ctx.env.root, repo).map_err(|fault| said(fault.to_string()))?;
    let wanted: Vec<Option<&str>> = branches
        .iter()
        .map(|branch| Some(branch.as_str()))
        .collect();
    let want = cover(&stacks, &wanted, &[]);

    if let Some(owner) = claim_owner(ctx, state, (name, repo), &stacks, &want)? {
        return Err(said(format!(
            "{repo} {} (or a stack or issue it touches) is claimed by workspace {owner}{}",
            branches.join(" <- "),
            holder_note(ctx, state, &owner)
        )));
    }

    Ok(())
}

/// `overbridge start <repo> --stack <id>...`.
pub(super) fn start_stack(
    ctx: &mut Ctx<'_>,
    repo: &str,
    ids: &[String],
    flags: &StackFlags<'_>,
) -> Result<(), Failure> {
    let said = Failure::say;

    preflight(ctx, ids)?;
    let spec = get_repo(ctx, repo)?;

    fetch_once(ctx, &spec)?;
    let default =
        default_branch(&ctx.env.root, &spec, GIT_LIMIT).map_err(|fault| said(fault.to_string()))?;
    let config = committed_config(ctx, &spec, &default)?;
    let block = project_management(&config, (repo, &default))?;
    let bare = bare_path(&ctx.env.root, repo);
    let path = (ctx.var)("PATH");
    let names = ItemNames::new(block, &bare, path.as_deref(), ctx.items).map_err(named)?;

    // resolve every item before anything exists, so a typo in the last id leaves nothing behind
    let (titles, branches) = resolve_branches(&names, ids)?;
    let (bottom_id, bottom_branch) = ids
        .first()
        .zip(branches.first())
        .ok_or_else(|| Failure::say("a stack needs at least two items"))?;
    let name = stack_name(
        &names,
        (bottom_id, repo, titles.first().map(String::as_str)),
        flags.name,
        crate::next_major(ctx),
    )?;
    let state = read_state_value(ctx)?.unwrap_or_else(|| serde_json::json!({"workspaces": {}}));
    let id_of = |branch: &str| names.id_from_branch(branch).unwrap_or_default();

    let topic = format!("stack:{repo}:{}", ids.join(","));
    let same = |held: &str| ids.contains(&id_of(held));
    let wanted = names::Wanted {
        repo,
        branch: bottom_branch,
        topic: &topic,
        same: &same,
    };

    if let Some(holder) = holder_of(ctx, &state, wanted, (&name, flags.name), &id_of) {
        return join(ctx, &holder, bottom_id, flags);
    }
    let probe = Probe {
        var: ctx.var,
        bare: &bare,
    };

    create_stack(
        ctx,
        &Planned {
            names: &names,
            probe: &probe,
            config: &config,
            state: &state,
            branches: &branches,
            ids,
            wanted,
            name: &name,
        },
        flags,
    )
}

/// What a new stack workspace is built from.
struct Planned<'plan> {
    names: &'plan ItemNames<'plan>,
    probe: &'plan Probe<'plan>,
    config: &'plan serde_json::Value,
    state: &'plan serde_json::Value,
    /// The plain branch of each item, bottom first.
    branches: &'plan [String],
    ids: &'plan [String],
    wanted: names::Wanted<'plan>,
    name: &'plan str,
}

/// Refuse what cannot be a stack before anything is read or made.
fn preflight(ctx: &Ctx<'_>, ids: &[String]) -> Result<(), Failure> {
    if let Some(twice) = repeated(ids) {
        return Err(Failure::say(format!("{twice} is listed twice in --stack")));
    }
    let installed = Gh {
        var: ctx.var,
        dir: &ctx.env.root,
    }
    .has_stack();

    if !installed {
        return Err(Failure::say(
            "gh-stack is not installed: run `gh extension install github/gh-stack`",
        ));
    }

    Ok(())
}

/// Create the stack's workspace and branches.
fn create_stack(
    ctx: &mut Ctx<'_>,
    planned: &Planned<'_>,
    flags: &StackFlags<'_>,
) -> Result<(), Failure> {
    let Planned {
        names,
        probe,
        config,
        state,
        branches,
        ids,
        wanted,
        name,
    } = *planned;
    let repo = wanted.repo;
    let [bottom_id, ..] = ids else {
        return Err(Failure::say("a stack needs at least two items"));
    };
    let item = ItemRef {
        names,
        id: bottom_id,
    };

    refuse_taken(ctx, probe, state, (name, repo), branches)?;
    // after the cheap refusals, since agent-rules may read the bottom item and its parents
    let asks = super::agent_name(ctx, name, wanted.topic)?;
    let agent = new_agent(ctx, &asks, flags.agent, &item)?;
    let branches = unused_branches(
        names,
        probe,
        (ids, branches),
        (Unique::of(config), ctx.now_ms),
    )?;
    let [bottom_branch, ..] = branches.as_slice() else {
        return Err(Failure::say("a stack needs at least two items"));
    };
    let pairs: Vec<(&str, &str)> = ids
        .iter()
        .map(String::as_str)
        .zip(branches.iter().map(String::as_str))
        .collect();
    let default_prompt = format!("/loop-item {bottom_id}. {}", brief(repo, &pairs));
    let prompts = Prompts {
        prompt: flags.prompt,
        default: Some(&default_prompt),
    };
    let layers = Layers {
        branches: &branches,
        made: &branches,
    };
    let asked = if flags.name.is_some() {
        Name::Exact(name)
    } else {
        Name::From(name)
    };

    open_workspace(
        ctx,
        &Opened {
            name: asked,
            repo,
            branch: bottom_branch,
            prompts,
            agent: agent.as_deref(),
            layers: Some(layers),
            topic: wanted.topic,
            same: wanted.same,
            task: false,
            planning: true,
            base: None,
            local_dir: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_repeat_is_the_second_one() {
        assert_eq!(repeated(&["5", "6", "5", "6"]), Some(&"5"));
        assert_eq!(repeated(&["5", "6"]), None);
    }

    #[test]
    fn the_brief_numbers_the_layers_from_the_bottom() {
        assert_eq!(
            brief("app", &[("5", "5-a"), ("6", "6-b")]),
            "This workspace holds a gh stack of 2 layers, bottom first: 1. 5 (5-a); 2. 6 (6-b). You start on layer 1. Move up with 'gh stack up' and run 'overbridge pr app' after each move."
        );
    }
}
