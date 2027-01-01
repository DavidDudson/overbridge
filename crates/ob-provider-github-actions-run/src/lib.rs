//! GitHub Actions behind the CI port: run links, failing step logs, reruns and default-branch status.
//! The default-branch query is the forge's GraphQL rollup, in `ob-watch`.

mod logs;
mod runs;

use std::collections::BTreeMap;

use ob_forge::CiRuns;
use ob_prlist::Bots;
use ob_watch::{CiProvider, MainRead, read_main_status};

pub const CI: CiProvider = CiProvider {
    runs: CiRuns {
        ids: runs::ids,
        log: logs::log,
        rerun: runs::rerun,
        commit_runs: runs::commit_runs,
        failed_runs: runs::failed_runs,
    },
    main_status,
};

fn main_status(
    bots: Bots,
    slugs: &[String],
    graphql: &mut dyn FnMut(&str) -> String,
) -> Option<BTreeMap<String, MainRead>> {
    read_main_status(bots, slugs, |query| graphql(query))
}
