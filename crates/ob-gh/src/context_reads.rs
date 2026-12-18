//! The reads behind `PrContextStore` (ports of `contextDeps` and `bareGit` in `src/pr-context-run.ts`): GitHub through the item store, the
//! bundle files, the CI log cache and git in a registered repo's bare clone. The server hands it the shared store and rate gate; a
//! command with no server hands it a throwaway store and no gate. Where a repo's clone is stays with the caller (`bare`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::bulk::{GhBulk, GraphQl};
use crate::ci_logs::{LogStore, fetch_logs, render_sections};
use crate::context::{
    ContextProbe, Git, GitResult, LogTarget, PrContext, RawContext, context_query, parse_context,
};
use crate::context_files::{list_stored, probe_of, read_stored, write_stored};
use crate::context_store::{ContextDeps, LOG_LINES};
use crate::error::{ReadError, StoreError};
use crate::query::Parsed;
use crate::rate::{RateBudget, RateGate};

/// How long one git call may run before it is killed and read as failed.
const GIT_LIMIT: Duration = Duration::from_secs(120);

/// Where a registered repo's bare clone is, from its `owner/name`; none when no clone is registered.
pub type BareOf = Box<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut source) = pipe {
            drop(source.read_to_end(&mut buf));
        }
        String::from_utf8_lossy(&buf).trim().to_owned()
    })
}

/// Git inside the bare clone of a registered repo.
#[derive(Debug, Clone)]
pub struct BareGit {
    dir: PathBuf,
}

impl BareGit {
    fn out(&self, args: &[&str]) -> GitResult {
        let failed = GitResult {
            ok: false,
            stdout: String::new(),
        };
        let Ok(mut child) = Command::new("git")
            .arg("--git-dir")
            .arg(&self.dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return failed;
        };
        let stdout = drain(child.stdout.take());
        let status = ob_spawn::wait_within(&mut child, GIT_LIMIT);
        let text = stdout.join().unwrap_or_default();

        status.map_or(failed, |done| GitResult {
            ok: done.success(),
            stdout: text,
        })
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
}

impl<Transport: GraphQl> ContextReads<Transport> {
    /// Reads over `bulk`, with bundles and logs under `meta`.
    #[must_use]
    pub fn new(
        bulk: GhBulk<Transport>,
        meta: &Path,
        bare: BareOf,
        gate: Option<Arc<RateGate>>,
    ) -> Self {
        Self {
            bulk,
            meta: meta.to_path_buf(),
            bare,
            gate,
        }
    }
}

impl<Transport: GraphQl> ContextDeps for ContextReads<Transport> {
    type Clone = BareGit;

    async fn graphql(&self, slug: &str, pr: u64) -> Result<Parsed<RawContext>, ReadError> {
        let (owner, name) = slug.split_once('/').unwrap_or((slug, ""));
        let slug_text = slug.to_owned();

        self.bulk
            .query(
                &context_query(),
                &json!({ "owner": owner, "name": name, "pr": pr }),
                false,
                |reply| parse_context(reply, &slug_text, pr),
            )
            .await
    }

    fn probe(&self, slug: &str, pr: u64) -> Option<ContextProbe> {
        probe_of(&self.bulk.peek(slug, pr)?)
    }

    fn logs(
        &self,
        slug: &str,
        target: &LogTarget,
    ) -> impl Future<Output = Result<String, ReadError>> + Send {
        let read = fetch_logs(&LogStore::new(&self.meta), slug, target)
            .map(|sections| render_sections(&sections, LOG_LINES))
            .map_err(|err| err.0);
        if let (Err(text), Some(gate)) = (&read, &self.gate) {
            let _seen = gate.observe(text, RateBudget::Core);
        }
        std::future::ready(read.map_err(ReadError::Reported))
    }

    fn git(&self, slug: &str) -> Option<BareGit> {
        let dir = (self.bare)(slug)?;

        dir.exists().then_some(BareGit { dir })
    }

    fn read(&self, slug: &str, pr: u64) -> Option<PrContext> {
        read_stored(&self.meta, slug, pr)
    }

    fn write(&self, bundle: &PrContext) -> Result<(), StoreError> {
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
