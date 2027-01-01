//! The work list of GitHub Issues: one read per repo, of its issues or its Projects board.

use ob_ids::{GithubRepo, RepoSlug};
use ob_refresh::add_issue_facts;
use ob_refresh::worklist_board::{Ctx, Fail, Scope, github_rows, parse_project, project_rows};
use ob_refresh::worklist_port::{
    Listed, Planned, ProjectBlock, RepoBoard, Source, WorkListProvider,
};
use ob_refresh::worklist_waits::Walk;

pub const WORK: WorkListProvider = WorkListProvider {
    name: "github",
    program: "gh",
    key: "gh",
    label: "Github",
    plan,
    read,
    reader: crate::project::READ,
};

fn slug_of(url: &str, project: &str) -> Option<String> {
    url.parse::<GithubRepo>()
        .ok()
        .map(|repo| repo.to_string())
        .or_else(|| {
            project
                .parse::<RepoSlug>()
                .ok()
                .map(|slug| slug.to_string())
        })
}

#[expect(clippy::unnecessary_wraps, reason = "the port's signature")]
fn plan(
    provider: &'static WorkListProvider,
    repos: &[(&RepoBoard, &ProjectBlock)],
) -> Result<Planned, Fail> {
    let mut planned = Planned::default();

    for &(board, pm) in repos {
        let Some(slug) = slug_of(&board.url, &pm.project) else {
            planned.cannot.push(format!(
                "{}: cannot tell the GitHub repo from {}",
                board.repo, board.url
            ));

            continue;
        };
        let owner = slug.split('/').next();
        let project = pm
            .worklist_project
            .as_deref()
            .filter(|spec| !spec.is_empty())
            .and_then(|spec| {
                let parsed = parse_project(spec, owner, pm.statuses.as_deref());

                if parsed.is_none() {
                    planned
                        .bad
                        .push(format!("{}: bad worklist-project {spec}", board.repo));
                }

                parsed
            });

        planned.sources.push(Source::Repo {
            provider,
            repo: board.repo.clone(),
            slug,
            columns: board.columns.clone(),
            scope: pm.scope,
            project,
            list_pulls: false,
            join: pm.join,
        });
    }

    Ok(planned)
}

/// The issues, with their owners, PRs and what they block when the forge is not paused.
fn read(ctx: &Ctx<'_>, source: &Source, facts: bool) -> Result<Listed, Fail> {
    let Source::Repo {
        repo,
        slug,
        columns,
        scope,
        project,
        ..
    } = source
    else {
        return Err(Fail::Unsupported);
    };
    let rows = project.as_ref().map_or_else(
        || github_rows(ctx, slug, repo, columns, scope.unwrap_or(Scope::Assigned)),
        |board| project_rows(ctx, board, slug, repo, columns),
    )?;
    let mut listed = Listed {
        rows,
        ..Listed::default()
    };

    if facts {
        let mut walk = Walk::new(&listed.rows);

        listed.unread = add_issue_facts(ctx, slug, &mut listed.rows, &mut walk).err();

        if listed.unread.is_none() {
            listed.uncounted = walk.follow(ctx).err();
        }
        listed.limits = walk.limits();
        listed.reread = walk.reread();
        listed.waits = walk.waits(repo);
    }

    Ok(listed)
}
