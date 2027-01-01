//! The work list of Jira tickets: repos on one project, filter and site share a read.

use ob_ids::GithubRepo;
use ob_refresh::worklist_board::{Ctx, Fail, Scope};
use ob_refresh::worklist_port::{
    Listed, Planned, ProjectBlock, RepoBoard, Source, WorkListProvider,
};
use ob_refresh::worklist_refresh::why;

use crate::work_rows::{follow_blocked, jira_rows, jql_of};

pub const WORK: WorkListProvider = WorkListProvider {
    name: "jira",
    program: "jira",
    key: "jira",
    label: "Jira",
    plan,
    read,
    reader: crate::reader::READ,
};

type Group<'a> = (
    (String, Option<String>, Option<String>),
    Vec<(&'a RepoBoard, &'a ProjectBlock)>,
);

fn plan(
    provider: &'static WorkListProvider,
    repos: &[(&RepoBoard, &ProjectBlock)],
) -> Result<Planned, Fail> {
    let mut groups: Vec<Group<'_>> = Vec::new();

    for &(board, pm) in repos {
        if !pm.project.is_ascii() {
            return Err(Fail::Unsupported);
        }
        let key = (pm.project.to_uppercase(), pm.jql.clone(), pm.url.clone());

        match groups.iter_mut().find(|(held, _)| *held == key) {
            Some((_, group)) => group.push((board, pm)),
            None => groups.push((key, vec![(board, pm)])),
        }
    }
    let sources = groups
        .into_iter()
        .map(|((project, filter, site), group)| Source::Tickets {
            provider,
            slugs: group
                .iter()
                .filter(|(_, pm)| pm.join)
                .filter_map(|(board, _)| {
                    let slug = board.url.parse::<GithubRepo>().ok()?;

                    Some((board.repo.clone(), slug.to_string()))
                })
                .collect(),
            project,
            repos: group.iter().map(|(board, _)| board.repo.clone()).collect(),
            filter,
            site: site.filter(|site| !site.is_empty()),
            scope: None,
        })
        .collect();

    Ok(Planned {
        sources,
        ..Planned::default()
    })
}

/// The tickets and the walk over what they block; the engine reads the PRs that name them.
fn read(ctx: &Ctx<'_>, source: &Source, _: bool) -> Result<Listed, Fail> {
    let Source::Tickets {
        project,
        repos,
        filter,
        site,
        scope,
        ..
    } = source
    else {
        return Err(Fail::Unsupported);
    };
    let jql = jql_of(project, filter.as_deref(), scope.unwrap_or(Scope::Assigned));
    let (rows, mut walk) = jira_rows(ctx, project, repos, &jql, site.as_deref())?;
    let uncounted = follow_blocked(ctx, &mut walk)
        .err()
        .map(|fail| why(&fail).to_owned());

    Ok(Listed {
        rows,
        unread: None,
        uncounted,
        limits: walk.limits(),
        reread: walk.reread(),
        waits: walk.waits(project),
    })
}
