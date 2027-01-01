//! The CI port: a provider's runs, and the status of each default branch.

use std::collections::BTreeMap;

use ob_forge::CiRuns;
use ob_prlist::Bots;

use crate::mainred::MainRead;

/// Reads the default branches; see [`CiProvider::main_status`].
pub type MainStatuses = fn(
    bots: Bots,
    slugs: &[String],
    graphql: &mut dyn FnMut(&str) -> String,
) -> Option<BTreeMap<String, MainRead>>;

#[derive(Debug, Clone, Copy)]
pub struct CiProvider {
    pub runs: CiRuns,
    /// Each of `slugs`' default branches, over one GraphQL query `graphql` sends; none when the reply cannot be read.
    pub main_status: MainStatuses,
}
