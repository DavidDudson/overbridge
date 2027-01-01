//! The dependency port over Jira: a "Blocks" link between two tickets.

use ob_refresh::worklist_board::Runner;
use ob_refresh::worklist_link::{End, LinkError, LinkProvider, call};
use ob_tickets::is_project_key;

pub const LINK: LinkProvider = LinkProvider {
    name: "jira",
    tickets: true,
    link,
};

fn link(runner: &dyn Runner, waits: End<'_>, on: End<'_>) -> Option<Result<(), LinkError>> {
    (is_project_key(waits.key) && is_project_key(on.key)).then(|| {
        // jira-cli takes the inward issue first, which is the one that blocks
        call(
            runner,
            &["jira", "issue", "link", on.key, waits.key, "Blocks"],
        )
        .map(drop)
    })
}
