//! The dependency port over GitHub Issues: a "blocked by" issue dependency.

use ob_refresh::worklist_board::Runner;
use ob_refresh::worklist_link::{End, LinkError, LinkProvider, call};
use url::{Position, Url};

pub const LINK: LinkProvider = LinkProvider {
    name: "github",
    tickets: false,
    link,
};

struct Issue {
    host: String,
    path: String,
}

/// The API path of the issue page `url`; a pull request has no dependencies.
fn issue_of(url: &str) -> Option<Issue> {
    let page = Url::parse(url).ok().filter(|page| {
        page.scheme() == "https" && page.query().is_none() && page.fragment().is_none()
    })?;
    let parts: Vec<&str> = page.path_segments()?.collect();
    let &[owner, repo, "issues", number] = parts.as_slice() else {
        return None;
    };

    number.parse::<u64>().ok().map(|number| Issue {
        host: page[Position::BeforeUsername..Position::AfterPort].to_owned(),
        path: format!("repos/{owner}/{repo}/issues/{number}"),
    })
}

fn link(runner: &dyn Runner, waits: End<'_>, on: End<'_>) -> Option<Result<(), LinkError>> {
    let waiting = waits.url.and_then(issue_of)?;
    let holding = on.url.and_then(issue_of)?;

    Some(block(runner, &waiting, &holding))
}

fn block(runner: &dyn Runner, waiting: &Issue, holding: &Issue) -> Result<(), LinkError> {
    // the dependency names the blocker by its database id, not its number
    let id = call(
        runner,
        &[
            "gh",
            "api",
            "--hostname",
            &holding.host,
            &holding.path,
            "--jq",
            ".id",
        ],
    )?;

    call(
        runner,
        &[
            "gh",
            "api",
            "--hostname",
            &waiting.host,
            "--method",
            "POST",
            &format!("{}/dependencies/blocked_by", waiting.path),
            "-F",
            &format!("issue_id={}", id.trim()),
        ],
    )
    .map(drop)
}
