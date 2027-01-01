//! The reads behind `PrContextStore`: GitHub through the item store, the bundle files, the CI log cache and git
//! in a registered repo's bare clone.
//!
//! The server passes its shared store and rate gate; a serverless command a throwaway store and no gate. The
//! caller decides where a clone is (`bare`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_gitrun::Git as GitCall;
use ob_prlist::Bots;
use serde_json::json;

use crate::bulk::{GhBulk, GraphQl};
use crate::context::{ContextProbe, Git, GitResult, RawContext, context_query, parse_context};
use crate::context_store::{ContextDeps, LOG_LINES};
use crate::query::Parsed;
use ob_forge::{BareOf, CiRuns, render_sections};
use ob_forge::{LogTarget, PrContext};
use ob_forge::{list_stored, read_stored, write_stored};
use ob_ghcli::{RateBudget, RateGate};

/// How long one git call may run before it is killed and read as failed.
const GIT_LIMIT: Duration = Duration::from_secs(120);

/// Git inside the bare clone of a registered repo.
#[derive(Debug, Clone)]
pub struct BareGit {
    dir: PathBuf,
}

impl BareGit {
    fn out(&self, args: &[&str]) -> GitResult {
        GitCall::new()
            .arg("--git-dir")
            .arg(&self.dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .run(GIT_LIMIT)
            .map_or(
                GitResult {
                    ok: false,
                    stdout: String::new(),
                },
                |said| GitResult {
                    ok: said.ok,
                    stdout: said.stdout.trim().to_owned(),
                },
            )
    }
}

impl Git for BareGit {
    fn run(&self, args: &[&str]) -> impl Future<Output = GitResult> + Send {
        std::future::ready(self.out(args))
    }
}

impl<Transport: GraphQl> std::fmt::Debug for ContextReads<Transport> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("ContextReads")
            .field("meta", &self.meta)
            .finish_non_exhaustive()
    }
}

/// The reads of one store: `gate` is the shared rate gate (none for a command's own throwaway store).
pub struct ContextReads<Transport: GraphQl> {
    bulk: GhBulk<Transport>,
    meta: PathBuf,
    bare: BareOf,
    gate: Option<Arc<RateGate>>,
    runs: CiRuns,
    bots: Bots,
}

impl<Transport: GraphQl> ContextReads<Transport> {
    /// Reads over `bulk`, with bundles and logs under `meta`.
    #[must_use]
    pub fn new(
        bulk: GhBulk<Transport>,
        meta: &Path,
        bare: BareOf,
        gate: Option<Arc<RateGate>>,
        (runs, bots): (CiRuns, Bots),
    ) -> Self {
        Self {
            bulk,
            meta: meta.to_path_buf(),
            bare,
            gate,
            runs,
            bots,
        }
    }
}

impl<Transport: GraphQl> ContextDeps for ContextReads<Transport> {
    type Clone = BareGit;

    async fn graphql(&self, slug: &str, pr: u64) -> Result<Parsed<RawContext>, String> {
        let (owner, name) = slug.split_once('/').unwrap_or((slug, ""));
        let slug_text = slug.to_owned();
        let bots = self.bots;

        self.bulk
            .query(
                &context_query(),
                &json!({ "owner": owner, "name": name, "pr": pr }),
                false,
                |reply| parse_context(bots, reply, &slug_text, pr),
            )
            .await
            .map_err(|error| error.to_string())
    }

    fn probe(&self, slug: &str, pr: u64) -> Option<ContextProbe> {
        probe_of(&self.bulk.peek(slug, pr)?)
    }

    fn logs(
        &self,
        slug: &str,
        link: &str,
    ) -> Option<impl Future<Output = Result<String, String>> + Send> {
        let target = LogTarget::from(&(self.runs.ids)(link)?);
        let read = (self.runs.log)(&self.meta, slug, &target, &|| None)
            .map(|found| render_sections(&found.sections, LOG_LINES))
            .map_err(|err| err.reason);
        if let (Err(text), Some(gate)) = (&read, &self.gate) {
            let _seen = gate.observe(text, RateBudget::Core);
        }
        Some(std::future::ready(read))
    }

    fn git(&self, slug: &str) -> Option<BareGit> {
        let dir = (self.bare)(slug)?;

        dir.exists().then_some(BareGit { dir })
    }

    fn read(&self, slug: &str, pr: u64) -> Option<PrContext> {
        read_stored(&self.meta, slug, pr)
    }

    fn write(&self, bundle: &PrContext) -> Result<(), String> {
        write_stored(&self.meta, bundle)
    }

    fn list(&self, slug: &str) -> Vec<u64> {
        list_stored(&self.meta, slug)
    }

    fn paused(&self) -> Option<String> {
        self.gate.as_ref()?.message()
    }

    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or_default()
            })
    }
}

/// What the item store knows of a PR, as the freshness rule reads it.
fn probe_of(held: &crate::bulk::Held) -> Option<ContextProbe> {
    let item = held.item.as_ref()?;
    Some(ContextProbe {
        at: Some(held.at),
        immutable: item.state == "MERGED" || item.state == "CLOSED",
        head_sha: item.head_sha.clone(),
        updated_at: item.updated_at.clone(),
        checks: item.checks.clone(),
        merge_state_status: item.merge_state_status.clone(),
    })
}
